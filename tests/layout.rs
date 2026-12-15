use eframe::egui;
use sync2gether::{i18n::Language, model::SessionState, ui};

fn context(language: Language) -> egui::Context {
    let ctx = egui::Context::default();
    ui::configure_language(&ctx, language);
    ctx
}

fn pt_br() -> egui::Context {
    context(Language::PtBr)
}

#[test]
fn layout_fits_supported_window_sizes_in_both_themes_and_languages() {
    for (light, language) in [false, true]
        .into_iter()
        .flat_map(|light| Language::ALL.map(|language| (light, language)))
    {
        for size in [[480.0, 480.0], [720.0, 540.0], [960.0, 640.0]] {
            for (state, demo) in std::iter::once((SessionState::Idle, false))
                .chain(SessionState::ALL.map(|state| (state, true)))
            {
                let ctx = context(language);
                ui::configure_theme(&ctx, light);
                for _ in 0..3 {
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                size.into(),
                            )),
                            ..Default::default()
                        },
                        |root| {
                            let actions = ui::draw(root, state, demo);
                            assert!(actions.is_empty());
                            assert!(
                                root.min_rect().width() <= size[0] + 1.0,
                                "horizontal overflow: {state:?}, demo={demo}, {language:?} at {size:?}: {:?}",
                                root.min_rect()
                            );
                        },
                    );
                    assert!(!output.shapes.is_empty(), "empty screen: {state:?}");
                    let text = visible_text(&output.shapes);
                    for removed in [
                        "O mesmo momento",
                        "Um play para vocês dois",
                        "Pela rede local ou VPN",
                        "A outra pessoa pode encontrar sua sala",
                        "Encerrar a sala desconecta",
                        "Cada pessoa abre a cópia",
                        "Uma vaga para você",
                        "Aceite para escolherem o filme juntos",
                        "Cada pessoa usa a própria cópia",
                    ] {
                        assert!(
                            !text.contains(removed),
                            "redundant copy {removed:?} in {state:?}, light={light}"
                        );
                    }
                    output.textures_delta.clear();
                }
            }
        }
    }
}

#[test]
fn real_session_layout_fits_without_starting_io() {
    use sync2gether::{
        player::Status,
        runtime::{Role, View},
    };
    for (light, language) in [false, true]
        .into_iter()
        .flat_map(|light| Language::ALL.map(|language| (light, language)))
    {
        for size in [[480.0, 480.0], [720.0, 540.0], [960.0, 640.0]] {
            for role in [Role::Local, Role::Host, Role::Guest] {
                let view = View { role, connected: true, status: "Aguardando os dois players ficarem prontos".into(), file: Some("Filme sintético.mkv".into()), room_key: "a".repeat(32), player: Status { loaded: true, paused: true, duration: 5400.0, position: 754.0, ..Default::default() }, error: Some("Erro de teste com texto longo para verificar a quebra de linha em janelas estreitas.".into()), ..Default::default() };
                let ctx = context(language);
                ui::configure_theme(&ctx, light);
                let mut inputs = ui::Inputs::default();
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())),
                        ..Default::default()
                    },
                    |root| {
                        assert!(ui::draw_live(root, &view, &mut inputs, None).is_empty());
                        assert!(root.min_rect().width() <= size[0] + 1.0);
                    },
                );
                output.textures_delta.clear();
            }
        }
    }
}

fn player_frame(
    ctx: &egui::Context,
    view: &sync2gether::runtime::View,
    inputs: &mut ui::Inputs,
    time: f64,
    events: Vec<egui::Event>,
) -> Vec<sync2gether::runtime::Command> {
    let mut actions = Vec::new();
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(640.0, 360.0),
            )),
            time: Some(time),
            events,
            ..Default::default()
        },
        |root| {
            actions = ui::draw_live(root, view, inputs, None);
        },
    );
    output.textures_delta.clear();
    actions
}
fn key(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn a_progress_drag_is_dropped_when_the_bar_cannot_be_seeked() {
    use sync2gether::{
        player::Status,
        runtime::{Role, View},
    };
    let ctx = pt_br();
    let mut inputs = ui::Inputs::default();
    inputs.player.fullscreen = true;
    inputs.seek = Some(42.0);
    let view = View {
        role: Role::Guest,
        matched: false,
        player: Status {
            loaded: true,
            paused: false,
            position: 20.0,
            duration: 120.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let actions = player_frame(&ctx, &view, &mut inputs, 0.0, vec![]);
    assert!(actions.is_empty());
    assert!(
        inputs.seek.is_none(),
        "a pending drag must not freeze the bar once seeking is refused"
    );
}

#[test]
fn player_controls_hide_reappear_and_keep_room_commands_coordinated() {
    use sync2gether::{
        player::Status,
        protocol::Control,
        runtime::{Command, Role, View},
    };
    let ctx = pt_br();
    let mut inputs = ui::Inputs::default();
    inputs.player.fullscreen = true;
    let mut view = View {
        player: Status {
            loaded: true,
            paused: false,
            position: 20.0,
            duration: 120.0,
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(
        player_frame(
            &ctx,
            &view,
            &mut inputs,
            0.0,
            vec![egui::Event::PointerMoved(egui::pos2(320.0, 130.0))]
        )
        .is_empty()
    );
    assert!(inputs.player.controls_visible);
    assert!(player_frame(&ctx, &view, &mut inputs, 3.1, vec![]).is_empty());
    assert!(!inputs.player.controls_visible);
    player_frame(
        &ctx,
        &view,
        &mut inputs,
        3.2,
        vec![egui::Event::PointerMoved(egui::pos2(321.0, 130.0))],
    );
    assert!(inputs.player.controls_visible);
    let actions = player_frame(&ctx, &view, &mut inputs, 3.3, vec![key(egui::Key::Space)]);
    assert!(matches!(
        actions.as_slice(),
        [Command::Control(Control::Pause)]
    ));
    view.player.paused = true;
    player_frame(&ctx, &view, &mut inputs, 8.0, vec![]);
    assert!(inputs.player.controls_visible);
    view.role = Role::Guest;
    view.ready = false;
    assert!(player_frame(&ctx, &view, &mut inputs, 8.1, vec![key(egui::Key::Space)]).is_empty());
    view.ready = true;
    view.preparing = true;
    let actions = player_frame(&ctx, &view, &mut inputs, 8.2, vec![key(egui::Key::Space)]);
    assert!(matches!(
        actions.as_slice(),
        [Command::Control(Control::Pause)]
    ));
    view.preparing = false;
    view.matched = true;
    let actions = player_frame(
        &ctx,
        &view,
        &mut inputs,
        8.3,
        vec![key(egui::Key::ArrowRight)],
    );
    assert!(matches!(actions.as_slice(), [Command::Control(Control::Seek(p))] if *p == 30.0));
    player_frame(&ctx, &view, &mut inputs, 8.4, vec![key(egui::Key::Escape)]);
    assert!(!inputs.player.fullscreen);
}
#[test]
fn dragging_progress_commits_once_without_toggling_playback() {
    use sync2gether::{
        player::Status,
        protocol::Control,
        runtime::{Command, View},
    };
    let ctx = pt_br();
    let mut inputs = ui::Inputs::default();
    inputs.player.fullscreen = true;
    let view = View {
        player: Status {
            loaded: true,
            paused: false,
            position: 20.0,
            duration: 120.0,
            ..Default::default()
        },
        ..Default::default()
    };
    player_frame(&ctx, &view, &mut inputs, 0.0, vec![]);
    let start = egui::pos2(96.0, 272.0);
    let end = egui::pos2(280.0, 272.0);
    let pointer_button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    player_frame(
        &ctx,
        &view,
        &mut inputs,
        0.1,
        vec![egui::Event::PointerMoved(start)],
    );
    assert!(
        player_frame(
            &ctx,
            &view,
            &mut inputs,
            0.2,
            vec![pointer_button(start, true)]
        )
        .is_empty()
    );
    assert!(
        player_frame(
            &ctx,
            &view,
            &mut inputs,
            4.0,
            vec![egui::Event::PointerMoved(end)]
        )
        .is_empty()
    );
    assert!(inputs.player.controls_visible);
    let actions = player_frame(
        &ctx,
        &view,
        &mut inputs,
        4.1,
        vec![pointer_button(end, false)],
    );
    assert!(
        matches!(actions.as_slice(), [Command::Control(Control::Seek(p))] if *p > 50.0 && *p < 90.0),
        "wrong actions on release"
    );
    assert!(inputs.seek.is_none());
}

#[test]
fn watching_alone_can_go_back_home_and_open_another_file() {
    use sync2gether::{
        player::Status,
        runtime::{Role, View},
    };
    let ctx = pt_br();
    let mut inputs = ui::Inputs::default();
    let mut view = View {
        role: Role::Local,
        watching: true,
        file: Some("Filme sintético.mkv".into()),
        player: Status {
            loaded: true,
            paused: false,
            position: 20.0,
            duration: 120.0,
            ..Default::default()
        },
        ..Default::default()
    };
    inputs.screen = ui::Screen::Watching;
    assert!(player_frame(&ctx, &view, &mut inputs, 0.0, vec![]).is_empty());
    assert_eq!(inputs.screen, ui::Screen::Watching);
    view.watching = false;
    assert!(player_frame(&ctx, &view, &mut inputs, 0.1, vec![]).is_empty());
    assert_eq!(
        inputs.screen,
        ui::Screen::Home,
        "leaving alone must return to the start screen"
    );
    view.loading = true;
    view.file = None;
    view.player = Status::default();
    player_frame(&ctx, &view, &mut inputs, 0.2, vec![]);
    assert_eq!(inputs.screen, ui::Screen::Preparation);
    view.loading = false;
    view.watching = true;
    view.file = Some("Outro filme.mkv".into());
    view.player = Status {
        loaded: true,
        paused: true,
        duration: 300.0,
        ..Default::default()
    };
    player_frame(&ctx, &view, &mut inputs, 0.3, vec![]);
    assert_eq!(inputs.screen, ui::Screen::Watching);
}

#[test]
fn media_shortcuts_do_not_intercept_focused_text_fields() {
    use sync2gether::{player::Status, runtime::View};
    let ctx = pt_br();
    let view = View {
        player: Status {
            loaded: true,
            paused: false,
            duration: 120.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut inputs = ui::Inputs::default();
    inputs.player.fullscreen = true;
    let mut text = String::new();
    for events in [
        vec![],
        vec![
            key(egui::Key::Space),
            key(egui::Key::F),
            key(egui::Key::M),
            key(egui::Key::ArrowRight),
        ],
    ] {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(640.0, 360.0),
                )),
                events,
                ..Default::default()
            },
            |root| {
                let field = root
                    .add(egui::TextEdit::singleline(&mut text).id(egui::Id::new("room_address")));
                field.request_focus();
                assert!(ui::draw_live(root, &view, &mut inputs, None).is_empty());
            },
        );
        output.textures_delta.clear();
    }
    assert!(inputs.player.fullscreen);
    assert_eq!(inputs.volume, 100.0);
}

fn visible_text(shapes: &[egui::epaint::ClippedShape]) -> String {
    fn collect(shape: &egui::Shape, text: &mut String) {
        match shape {
            egui::Shape::Text(t) => {
                text.push_str(&t.galley.job.text);
                text.push('\n');
            }
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect(shape, text);
                }
            }
            _ => {}
        }
    }
    let mut text = String::new();
    for shape in shapes {
        collect(&shape.shape, &mut text);
    }
    text
}

#[test]
fn stages_and_room_panel_fit_without_exposing_codes_or_statistics() {
    use sync2gether::{
        discovery::Room,
        player::Status,
        runtime::{JoinRequest, Role, View},
    };
    for light in [false, true] {
        for size in [[480.0, 480.0], [720.0, 540.0], [960.0, 640.0]] {
            for screen in [
                ui::Screen::Home,
                ui::Screen::Browse,
                ui::Screen::Preparation,
                ui::Screen::Watching,
            ] {
                for panel in [false, true] {
                    let mut view = View {
                        status: "Assistindo juntos".into(),
                        room_key: "private-token-never-visible".into(),
                        ..Default::default()
                    };
                    if screen == ui::Screen::Browse {
                        view.rooms = vec![Room {
                            name: "nome-comprido-do-dispositivo-anfitriao-para-teste-de-quebra"
                                .into(),
                            address: "100.64.0.2:7842".parse().unwrap(),
                        }];
                    } else if screen != ui::Screen::Home {
                        view.role = Role::Host;
                        view.connected = true;
                        view.file = Some("Um nome de filme comprido para testar a apresentação em janela estreita.mkv".into());
                        view.player = Status {
                            loaded: true,
                            paused: true,
                            duration: 5400.0,
                            ..Default::default()
                        };
                        view.ready = true;
                        view.matched = true;
                        view.peer_ready = true;
                        view.watching = screen == ui::Screen::Watching;
                        if screen == ui::Screen::Preparation {
                            view.join_request = Some(JoinRequest {
                                id: 1,
                                name: "notebook-ana".into(),
                                address: "100.64.0.3:34567".parse().unwrap(),
                            });
                        }
                    }
                    let ctx = pt_br();
                    ui::configure_theme(&ctx, light);
                    let mut inputs = ui::Inputs::default();
                    inputs.screen = screen;
                    inputs.room_panel = panel;
                    for _ in 0..3 {
                        let mut output = ctx.run_ui(
                            egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    size.into(),
                                )),
                                ..Default::default()
                            },
                            |root| {
                                assert!(ui::draw_live(root, &view, &mut inputs, None).is_empty());
                                assert!(
                                    root.min_rect().width() <= size[0] + 1.0,
                                    "overflow at {size:?}, {screen:?}, panel={panel}"
                                );
                            },
                        );
                        let text = visible_text(&output.shapes);
                        output.textures_delta.clear();
                        assert!(!text.contains("private-token"));
                        assert!(!text.contains("Diferença estimada"));
                        assert!(!text.contains("Ida e volta"));
                        if screen == ui::Screen::Preparation {
                            assert!(inputs.player.video_rect.is_none());
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn reconnection_keeps_the_player_and_changing_media_returns_to_preparation() {
    use sync2gether::{
        player::Status,
        runtime::{Role, View},
    };
    let ctx = pt_br();
    let mut inputs = ui::Inputs::default();
    let mut view = View {
        role: Role::Guest,
        watching: true,
        connected: true,
        player: Status {
            loaded: true,
            paused: true,
            duration: 120.0,
            ..Default::default()
        },
        ..Default::default()
    };
    player_frame(&ctx, &view, &mut inputs, 0.0, vec![]);
    assert_eq!(inputs.screen, ui::Screen::Watching);
    view.connected = false;
    player_frame(&ctx, &view, &mut inputs, 1.0, vec![]);
    assert_eq!(inputs.screen, ui::Screen::Watching);
    view.connected = true;
    view.watching = false;
    player_frame(&ctx, &view, &mut inputs, 2.0, vec![]);
    assert_eq!(inputs.screen, ui::Screen::Preparation);
    view.role = Role::Local;
    player_frame(&ctx, &view, &mut inputs, 3.0, vec![]);
    assert_eq!(inputs.screen, ui::Screen::Home);
}

fn find_label(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
    match shape {
        egui::Shape::Text(text) if text.galley.job.text == label => {
            Some(text.galley.rect.translate(text.pos.to_vec2()).center())
        }
        egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find_label(shape, label)),
        _ => None,
    }
}
fn click_label(
    ctx: &egui::Context,
    view: &sync2gether::runtime::View,
    inputs: &mut ui::Inputs,
    label: &str,
) -> Vec<sync2gether::runtime::Command> {
    click_label_at_size(ctx, view, inputs, label, [960.0, 800.0])
}
fn click_label_at_size(
    ctx: &egui::Context,
    view: &sync2gether::runtime::View,
    inputs: &mut ui::Inputs,
    label: &str,
    size: [f32; 2],
) -> Vec<sync2gether::runtime::Command> {
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())),
            ..Default::default()
        },
        |root| {
            let _ = ui::draw_live(root, view, inputs, None);
        },
    );
    let position = output
        .shapes
        .iter()
        .find_map(|shape| find_label(&shape.shape, label));
    output.textures_delta.clear();
    let position = position.unwrap_or_else(|| panic!("label not found: {label}"));
    let mut actions = Vec::new();
    for pressed in [true, false] {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())),
                events: vec![
                    egui::Event::PointerMoved(position),
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |root| {
                actions.extend(ui::draw_live(root, view, inputs, None));
            },
        );
        output.textures_delta.clear();
    }
    actions
}
#[test]
fn room_buttons_return_commands_and_play_is_disabled_until_both_are_ready() {
    use sync2gether::{
        protocol::{Control, PORT},
        runtime::{Command, JoinRequest, Role, View},
    };
    let ctx = pt_br();
    let mut inputs = ui::Inputs::default();
    let mut view = View::default();
    let text = preparation_text_of(&ctx, &view, &mut inputs);
    assert!(
        !text.contains("rede local"),
        "a rede local fica nas opções avançadas"
    );
    assert!(matches!(
        click_label(&ctx, &view, &mut inputs, "Criar sala").as_slice(),
        [Command::HostInternet(relay)] if relay == sync2gether::network::relay::DEFAULT_RELAY
    ));
    assert!(text.contains("Entrar com código"));
    assert_eq!(inputs.screen, ui::Screen::Home);
    inputs.lan = true;
    assert!(matches!(
        click_label(&ctx, &view, &mut inputs, "Criar sala na rede local").as_slice(),
        [Command::HostAuto(PORT)]
    ));
    assert!(matches!(
        click_label(&ctx, &view, &mut inputs, "Procurar na rede local").as_slice(),
        [Command::Discover]
    ));
    assert_eq!(inputs.screen, ui::Screen::Browse);
    view.role = Role::Host;
    view.join_request = Some(JoinRequest {
        id: 123,
        name: "notebook-ana".into(),
        address: "100.64.0.3:34567".parse().unwrap(),
    });
    assert!(matches!(
        click_label(&ctx, &view, &mut inputs, "Aceitar").as_slice(),
        [Command::Approve {
            id: 123,
            accept: true
        }]
    ));
    view.join_request = None;
    view.connected = true;
    assert!(click_label(&ctx, &view, &mut inputs, "Escolha seu arquivo para começar").is_empty());
    view.file = Some("Filme.mkv".into());
    view.ready = true;
    assert!(matches!(
        click_label(&ctx, &view, &mut inputs, "Começar a assistir").as_slice(),
        [Command::Control(Control::Play)]
    ));
}

#[test]
fn preparation_primary_action_is_visible_at_supported_sizes() {
    for size in [[480.0, 480.0], [720.0, 540.0], [960.0, 640.0]] {
        for light in [false, true] {
            let ctx = pt_br();
            ctx.enable_accesskit();
            ui::configure_theme(&ctx, light);
            let mut inputs = ui::Inputs::default();
            for _ in 0..3 {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())),
                        ..Default::default()
                    },
                    |root| {
                        assert!(
                            ui::draw_with_inputs(root, SessionState::Ready, true, &mut inputs)
                                .is_empty()
                        );
                    },
                );
                output.textures_delta.clear();
                let action = output
                    .shapes
                    .iter()
                    .find_map(|shape| {
                        find_label(&shape.shape, "Começar a assistir")
                            .map(|center| (center, shape.clip_rect))
                    })
                    .unwrap_or_else(|| {
                        panic!("primary action missing: {}", visible_text(&output.shapes))
                    });
                let bounds = output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .unwrap()
                    .nodes
                    .iter()
                    .find_map(|(_, node)| {
                        (node.label() == Some("Começar a assistir"))
                            .then(|| node.bounds())
                            .flatten()
                    })
                    .expect("primary button missing from accessibility tree");
                let bounds = egui::Rect::from_min_max(
                    egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                    egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
                );
                assert!(
                    action.1.contains_rect(bounds),
                    "primary action clipped at {size:?}, light={light}: {bounds:?} in {:?}",
                    action.1
                );
                output.textures_delta.clear();
            }
        }
    }
}

#[test]
fn home_actions_are_visible_in_the_smallest_window() {
    for light in [false, true] {
        let ctx = pt_br();
        ctx.enable_accesskit();
        ui::configure_theme(&ctx, light);
        for _ in 0..3 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(480.0, 480.0),
                    )),
                    ..Default::default()
                },
                |root| {
                    assert!(ui::draw(root, SessionState::Idle, true).is_empty());
                },
            );
            output.textures_delta.clear();
            for label in ["Criar sala", "Entrar com código", "Abrir um filme sozinho"] {
                let clip = output
                    .shapes
                    .iter()
                    .find_map(|shape| find_label(&shape.shape, label).map(|_| shape.clip_rect))
                    .unwrap_or_else(|| panic!("home action missing: {label}"));
                let bounds = output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .unwrap()
                    .nodes
                    .iter()
                    .find_map(|(_, node)| {
                        (node.label() == Some(label))
                            .then(|| node.bounds())
                            .flatten()
                    })
                    .unwrap();
                let bounds = egui::Rect::from_min_max(
                    egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                    egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
                );
                assert!(
                    clip.contains_rect(bounds),
                    "clipped home action: {label}, light={light}"
                );
            }
        }
    }
}

fn click_player_icon(
    ctx: &egui::Context,
    view: &sync2gether::runtime::View,
    inputs: &mut ui::Inputs,
    label: &str,
) -> Vec<sync2gether::runtime::Command> {
    ctx.enable_accesskit();
    let mut position = None;
    for _ in 0..3 {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(640.0, 360.0),
                )),
                ..Default::default()
            },
            |root| {
                assert!(ui::draw_live(root, view, inputs, None).is_empty());
            },
        );
        for (_, node) in output.platform_output.accesskit_update.unwrap().nodes {
            if node.label() == Some(label) {
                let rect = node.bounds().expect("icon must have accessible bounds");
                assert!(
                    rect.x1 - rect.x0 >= 30.0 && rect.y1 - rect.y0 >= 30.0,
                    "clipped icon: {label}"
                );
                position = Some(egui::pos2(
                    ((rect.x0 + rect.x1) * 0.5) as f32,
                    ((rect.y0 + rect.y1) * 0.5) as f32,
                ));
            }
        }
        output.textures_delta.clear();
    }
    let pos = position.unwrap_or_else(|| panic!("icon without accessible label: {label}"));
    let mut commands = Vec::new();
    for pressed in [true, false] {
        commands.extend(player_frame(
            ctx,
            view,
            inputs,
            0.0,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        ));
    }
    commands
}

#[test]
fn player_icon_menus_keep_audio_and_volume_local() {
    use sync2gether::{
        player::{Status, Track, TrackKind},
        runtime::{Command, Role, View},
    };
    let ctx = pt_br();
    ui::configure_theme(&ctx, false);
    let mut inputs = ui::Inputs::default();
    let view = View {
        role: Role::Guest,
        connected: true,
        watching: true,
        player: Status {
            loaded: true,
            paused: true,
            duration: 120.0,
            tracks: vec![Track {
                id: 2,
                kind: TrackKind::Audio,
                title: Some("Áudio de teste".into()),
                language: None,
                selected: false,
            }],
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(click_player_icon(&ctx, &view, &mut inputs, "Áudio e legendas").is_empty());
    assert!(matches!(
        click_label_at_size(&ctx, &view, &mut inputs, "Áudio de teste", [640.0, 360.0]).as_slice(),
        [Command::AudioTrack(2)]
    ));
    assert!(click_player_icon(&ctx, &view, &mut inputs, "Áudio e legendas").is_empty());
    assert!(matches!(
        click_label_at_size(&ctx, &view, &mut inputs, "Desativadas", [640.0, 360.0]).as_slice(),
        [Command::SubtitleTrack(None)]
    ));
    assert!(click_player_icon(&ctx, &view, &mut inputs, "Volume · M para silenciar").is_empty());
    assert!(
        matches!(click_label_at_size(&ctx, &view, &mut inputs, "Silenciar", [640.0, 360.0]).as_slice(), [Command::Volume(v)] if *v == 0.0)
    );
}

#[test]
fn player_shows_actionable_notices_and_omits_routine_status() {
    use sync2gether::{
        player::Status,
        runtime::{Role, View},
    };
    let mut view = View {
        role: Role::Host,
        watching: true,
        connected: true,
        status: "Assistindo juntos".into(),
        file: Some("Filme sintético.mkv".into()),
        player: Status {
            loaded: true,
            paused: true,
            duration: 120.0,
            ..Default::default()
        },
        ..Default::default()
    };
    for light in [false, true] {
        let ctx = pt_br();
        ui::configure_theme(&ctx, light);
        let mut inputs = ui::Inputs::default();
        for disconnected in [false, true] {
            view.connected = !disconnected;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(640.0, 360.0),
                    )),
                    ..Default::default()
                },
                |root| {
                    assert!(ui::draw_live(root, &view, &mut inputs, None).is_empty());
                },
            );
            output.textures_delta.clear();
            let title_color = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == "Filme sintético" => {
                        Some(text.galley.job.sections[0].format.color)
                    }
                    _ => None,
                })
                .expect("movie title missing");
            assert_eq!(
                title_color,
                egui::Color32::WHITE,
                "player title must stay readable in theme light={light}"
            );
            let text = visible_text(&output.shapes);
            assert!(!text.contains("Assistindo juntos"));
            assert!(!text.contains("Sessão pausada"));
            assert_eq!(
                text.contains("Esperando a outra pessoa voltar"),
                disconnected
            );
            assert_eq!(text.contains("em sincronia"), !disconnected);
            assert!(!text.contains("Opções da sala"));
            output.textures_delta.clear();
        }
    }
}

fn preparation_frame(view: &sync2gether::runtime::View, size: [f32; 2], light: bool) -> String {
    let ctx = pt_br();
    ui::configure_theme(&ctx, light);
    let mut inputs = ui::Inputs::default();
    let mut text = String::new();
    for _ in 0..3 {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())),
                ..Default::default()
            },
            |root| {
                assert!(ui::draw_live(root, view, &mut inputs, None).is_empty());
                assert!(root.min_rect().width() <= size[0] + 1.0);
            },
        );
        text = visible_text(&output.shapes);
        output.textures_delta.clear();
    }
    text
}

fn preparation_output(
    ctx: &egui::Context,
    view: &sync2gether::runtime::View,
    inputs: &mut ui::Inputs,
    events: Vec<egui::Event>,
) -> (egui::FullOutput, Vec<sync2gether::runtime::Command>) {
    let mut actions = Vec::new();
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(960.0, 800.0),
            )),
            events,
            ..Default::default()
        },
        |root| {
            actions = ui::draw_live(root, view, inputs, None);
        },
    );
    output.textures_delta.clear();
    (output, actions)
}

fn click_preparation_widget(
    ctx: &egui::Context,
    view: &sync2gether::runtime::View,
    inputs: &mut ui::Inputs,
    label: &str,
) -> egui::FullOutput {
    ctx.enable_accesskit();
    let mut position = None;
    for _ in 0..3 {
        let (output, actions) = preparation_output(ctx, view, inputs, vec![]);
        assert!(actions.is_empty());
        for (_, node) in output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
        {
            if node.label() == Some(label) {
                let bounds = node.bounds().expect("accessible control must have bounds");
                position = Some(egui::pos2(
                    ((bounds.x0 + bounds.x1) * 0.5) as f32,
                    ((bounds.y0 + bounds.y1) * 0.5) as f32,
                ));
            }
        }
    }
    let position = position.unwrap_or_else(|| panic!("accessible control not found: {label}"));
    let event = |pressed| egui::Event::PointerButton {
        pos: position,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let (_, actions) = preparation_output(
        ctx,
        view,
        inputs,
        vec![egui::Event::PointerMoved(position), event(true)],
    );
    assert!(actions.is_empty());
    let (output, actions) = preparation_output(ctx, view, inputs, vec![event(false)]);
    assert!(actions.is_empty());
    output
}

#[test]
fn clicking_each_file_name_copies_it_without_changing_playback() {
    use sync2gether::runtime::{Role, View};
    for light in [false, true] {
        for local in [false, true] {
            let ctx = pt_br();
            ui::configure_theme(&ctx, light);
            let mut inputs = ui::Inputs::default();
            let view = View {
                role: Role::Guest,
                connected: true,
                file: Some(format!("{}.mkv", "Minha cópia com nome longo ".repeat(8))),
                peer_file: Some(format!("{}.mp4", "Cópia da outra pessoa ".repeat(8))),
                peer_name: Some("Ana".into()),
                ..Default::default()
            };
            let output = click_preparation_widget(
                &ctx,
                &view,
                &mut inputs,
                if local {
                    "Copiar nome do seu arquivo"
                } else {
                    "Copiar nome do arquivo da outra pessoa"
                },
            );
            let expected = if local {
                view.file.as_ref().unwrap()
            } else {
                view.peer_file.as_ref().unwrap()
            };
            assert!(output.platform_output.commands.iter().any(
                |command| matches!(command, egui::OutputCommand::CopyText(name) if name == expected)
            ));
            let (output, actions) = preparation_output(&ctx, &view, &mut inputs, vec![]);
            assert!(actions.is_empty());
            let text = visible_text(&output.shapes);
            assert!(!text.contains("Nome completo") && !text.contains("Copiar nome"));
            assert!(text.contains("Nome copiado"));
            assert!(!inputs.player.fullscreen);
        }
    }
}

#[test]
fn preparation_changes_only_the_local_file_and_cancels_scheduled_start() {
    use sync2gether::{
        protocol::Control,
        runtime::{Command, Role, View},
    };
    for light in [false, true] {
        let ctx = pt_br();
        ui::configure_theme(&ctx, light);
        let mut inputs = ui::Inputs::default();
        let mut view = View {
            role: Role::Guest,
            connected: true,
            peer_file: Some("Companhia.mkv".into()),
            ..Default::default()
        };
        assert!(matches!(
            click_label(&ctx, &view, &mut inputs, "Escolher arquivo").as_slice(),
            [Command::Open]
        ));
        assert!(
            click_label(&ctx, &view, &mut inputs, "Escolha seu arquivo para começar").is_empty()
        );
        view.file = Some("Meu.mkv".into());
        assert!(matches!(
            click_label(&ctx, &view, &mut inputs, "Trocar arquivo").as_slice(),
            [Command::Open]
        ));
        let (output, _) = preparation_output(&ctx, &view, &mut inputs, vec![]);
        let text = visible_text(&output.shapes);
        assert_eq!(text.matches("Trocar arquivo").count(), 1);
        assert!(!text.contains("Nome completo") && !text.contains("Copiar nome"));
        view.preparing = true;
        view.scheduled = true;
        assert!(matches!(
            click_label(&ctx, &view, &mut inputs, "Cancelar início").as_slice(),
            [Command::Control(Control::Pause)]
        ));
        view.preparing = false;
        view.scheduled = false;
        view.player.blocked = true;
        let text = preparation_frame(&view, [960.0, 800.0], light);
        assert!(text.contains("Player indisponível"));
        assert!(click_label(&ctx, &view, &mut inputs, "Aguardando o player").is_empty());
    }
}

#[test]
fn connection_screen_reports_only_confirmed_stages_and_keeps_cancellation_visible() {
    use sync2gether::runtime::{Command, Role, View};
    for light in [false, true] {
        for size in [[480.0, 480.0], [720.0, 540.0], [960.0, 640.0]] {
            let ctx = pt_br();
            ctx.enable_accesskit();
            ui::configure_theme(&ctx, light);
            let mut inputs = ui::Inputs::default();
            let mut view = View {
                role: Role::Guest,
                peer_name: Some("Anfitrião de teste com um nome muito comprido ".repeat(8)),
                room_key: "private-token-never-visible".into(),
                ..Default::default()
            };
            for waiting in [false, true] {
                view.waiting_approval = waiting;
                for _ in 0..3 {
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                size.into(),
                            )),
                            ..Default::default()
                        },
                        |root| {
                            assert!(ui::draw_live(root, &view, &mut inputs, None).is_empty());
                            assert!(root.min_rect().width() <= size[0] + 1.0);
                        },
                    );
                    output.textures_delta.clear();
                    let text = visible_text(&output.shapes);
                    assert_eq!(text.contains("Anfitrião encontrado"), waiting);
                    assert_eq!(text.contains("Solicitação enviada"), waiting);
                    assert_eq!(text.contains("Aguardando aprovação"), waiting);
                    assert!(!text.contains("Começar a assistir"));
                    assert!(!text.contains("Escolham o mesmo filme"));
                    assert!(!text.contains("private-token"));
                    let clip = output
                        .shapes
                        .iter()
                        .find_map(|shape| {
                            find_label(&shape.shape, "Cancelar solicitação")
                                .map(|_| shape.clip_rect)
                        })
                        .expect("cancellation missing");
                    let bounds = output
                        .platform_output
                        .accesskit_update
                        .as_ref()
                        .unwrap()
                        .nodes
                        .iter()
                        .find_map(|(_, node)| {
                            (node.label() == Some("Cancelar solicitação"))
                                .then(|| node.bounds())
                                .flatten()
                        })
                        .expect("cancellation accessibility bounds missing");
                    assert!(
                        clip.contains_rect(egui::Rect::from_min_max(
                            egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                            egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
                        )),
                        "cancellation clipped at {size:?}, light={light}, waiting={waiting}"
                    );
                    output.textures_delta.clear();
                }
                assert!(matches!(
                    click_label_at_size(&ctx, &view, &mut inputs, "Cancelar solicitação", size)
                        .as_slice(),
                    [Command::Leave]
                ));
            }
            view.error = Some("Não foi possível alcançar o anfitrião.".into());
            let text = preparation_frame(&view, size, light);
            assert!(text.contains("Não foi possível conectar"));
            assert!(text.contains("Não foi possível alcançar o anfitrião."));
            assert!(!text.contains("Anfitrião encontrado"));
            assert!(!text.contains("Aguardando aprovação"));
            view.error = None;
            view.connected = true;
            let text = preparation_frame(&view, size, light);
            assert!(text.contains("Escolham o mesmo filme"));
            assert!(!text.contains("Cancelar solicitação"));
        }
    }
}

#[test]
fn room_browser_selects_the_room_and_preserves_manual_entry_after_discovery_failure() {
    use sync2gether::{
        discovery::Room,
        runtime::{Command, View},
    };
    for light in [false, true] {
        let ctx = pt_br();
        ui::configure_theme(&ctx, light);
        let mut inputs = ui::Inputs::default();
        inputs.lan = true;
        let mut view = View::default();
        click_label(&ctx, &view, &mut inputs, "Procurar na rede local");
        for address in ["192.168.1.10:7842", "192.168.1.20:7843"] {
            view.rooms = vec![Room {
                name: "Ana".into(),
                address: address.parse().unwrap(),
            }];
            assert!(
                matches!(click_label(&ctx, &view, &mut inputs, "Solicitar entrada").as_slice(),
                [Command::RequestJoin(selected)] if selected == address)
            );
        }
        view.rooms.clear();
        view.discovery_error = Some("Descoberta indisponível na rede de teste.".into());
        inputs.address = "endereço inválido".into();
        assert!(click_label(&ctx, &view, &mut inputs, "Solicitar entrada").is_empty());
        inputs.address = "192.168.1.30:7844".into();
        assert!(
            matches!(click_label(&ctx, &view, &mut inputs, "Solicitar entrada").as_slice(),
            [Command::RequestJoin(selected)] if selected == "192.168.1.30:7844")
        );
        assert!(matches!(
            click_label(&ctx, &view, &mut inputs, "Voltar").as_slice(),
            [Command::CancelDiscovery]
        ));
        assert_eq!(inputs.screen, ui::Screen::Home);
    }
}

#[test]
fn manual_address_accepts_enter_after_editing_in_the_same_frame() {
    use sync2gether::runtime::{Command, View};
    let ctx = pt_br();
    ui::configure_theme(&ctx, true);
    let view = View::default();
    let mut inputs = ui::Inputs::default();
    inputs.screen = ui::Screen::Browse;
    for _ in 0..3 {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(960.0, 800.0),
                )),
                ..Default::default()
            },
            |root| {
                assert!(ui::draw_live(root, &view, &mut inputs, None).is_empty());
            },
        );
        output.textures_delta.clear();
    }
    ctx.memory_mut(|memory| memory.request_focus(egui::Id::new("host_address")));
    let mut actions = Vec::new();
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(960.0, 800.0),
            )),
            events: vec![
                egui::Event::Text("192.168.1.10:7842".into()),
                key(egui::Key::Enter),
            ],
            ..Default::default()
        },
        |root| {
            actions = ui::draw_live(root, &view, &mut inputs, None);
        },
    );
    output.textures_delta.clear();
    assert!(
        matches!(actions.as_slice(), [Command::RequestJoin(address)] if address == "192.168.1.10:7842")
    );
}

#[test]
fn preparation_shows_both_files_and_explains_content_comparison_for_both_roles() {
    use sync2gether::runtime::{Role, View};
    for role in [Role::Host, Role::Guest] {
        for light in [false, true] {
            let mut view = View {
                role,
                connected: true,
                file: Some("Meu.filme.mkv".into()),
                peer_file: Some("Outro.nome.mp4".into()),
                verified: true,
                peer_verified: true,
                peer_ready: true,
                matched: true,
                ready: true,
                ..Default::default()
            };
            view.player.loaded = true;
            let text = preparation_frame(&view, [960.0, 1000.0], light);
            for label in [
                "Meu.filme.mkv",
                "Outro.nome.mp4",
                "Você",
                "Outra pessoa",
                "Os arquivos são iguais",
            ] {
                assert!(text.contains(label), "missing {label}: {text}");
            }
            assert!(!text.contains("Nome completo") && !text.contains("Copiar nome"));
            view.ready = false;
            let text = preparation_frame(&view, [960.0, 1000.0], light);
            assert!(text.contains("conexão estabilizar"));
            view.peer_file = view.file.clone();
            view.matched = false;
            let text = preparation_frame(&view, [960.0, 1000.0], light);
            assert!(text.contains("As cópias são diferentes"));
            assert!(!text.contains("Os arquivos são iguais"));
            assert!(text.contains("Escolham arquivos com o mesmo conteúdo"));
            for size in [[480.0, 480.0], [720.0, 540.0], [960.0, 640.0]] {
                view.file = Some(format!("{}.mkv", "Filme muito longo ".repeat(15)));
                view.peer_file = Some(format!("{}.mp4", "Outra edição ".repeat(20)));
                preparation_frame(&view, size, light);
            }
        }
    }
}

#[test]
fn cancelling_verification_keeps_the_room_and_start_is_blocked() {
    use sync2gether::{
        protocol::Verification,
        runtime::{Command, Role, View},
    };
    let ctx = pt_br();
    let mut inputs = ui::Inputs::default();
    let view = View {
        role: Role::Host,
        connected: true,
        loading: true,
        pending_file: Some("Novo.mkv".into()),
        file: Some("Anterior.mkv".into()),
        verification: Some(Verification {
            bytes: 42,
            total: 100,
        }),
        peer_file: Some("Companhia.mp4".into()),
        peer_loading: true,
        peer_verification: Some(Verification {
            bytes: 73,
            total: 100,
        }),
        ..Default::default()
    };
    let text = preparation_frame(&view, [960.0, 1000.0], false);
    assert!(text.contains("Novo.mkv"));
    assert!(!text.contains("Anterior.mkv"));
    assert!(text.contains("42%") && text.contains("73%"));
    assert!(matches!(
        click_label(&ctx, &view, &mut inputs, "Cancelar verificação").as_slice(),
        [Command::CancelOpen]
    ));
    assert!(
        click_label_at_size(
            &ctx,
            &view,
            &mut inputs,
            "Conferindo seu arquivo…",
            [960.0, 640.0]
        )
        .is_empty()
    );
}

#[test]
fn approval_actions_remain_visible_in_the_smallest_window() {
    for light in [false, true] {
        let ctx = pt_br();
        ctx.enable_accesskit();
        ui::configure_theme(&ctx, light);
        for _ in 0..3 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(480.0, 480.0),
                    )),
                    ..Default::default()
                },
                |root| {
                    ui::draw(root, SessionState::Approval, true);
                },
            );
            let clip = output
                .shapes
                .iter()
                .find_map(|shape| find_label(&shape.shape, "Aceitar").map(|_| shape.clip_rect))
                .expect("approval missing");
            let bounds = output
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .find_map(|(_, node)| {
                    (node.label() == Some("Aceitar"))
                        .then(|| node.bounds())
                        .flatten()
                })
                .expect("approval accessibility bounds missing");
            assert!(
                clip.contains_rect(egui::Rect::from_min_max(
                    egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                    egui::pos2(bounds.x1 as f32, bounds.y1 as f32)
                )),
                "approval action clipped"
            );
            output.textures_delta.clear();
        }
    }
}

#[test]
fn settings_icon_keeps_its_accessible_name_and_switches_the_theme() {
    let view = sync2gether::runtime::View::default();
    for light in [false, true] {
        let ctx = pt_br();
        ui::configure_theme(&ctx, light);
        let mut inputs = ui::Inputs::default();
        let _ = click_preparation_widget(&ctx, &view, &mut inputs, "Configurações");
        assert!(egui::Popup::is_any_open(&ctx));
        let (output, actions) = preparation_output(&ctx, &view, &mut inputs, vec![]);
        assert!(actions.is_empty());
        let text = visible_text(&output.shapes);
        assert!(
            text.contains("Escuro") && text.contains("Claro"),
            "settings menu did not open: {text}"
        );
        click_preparation_widget(
            &ctx,
            &view,
            &mut inputs,
            if light { "Escuro" } else { "Claro" },
        );
        assert_eq!(ctx.global_style().visuals.dark_mode, light);
    }
}

fn preparation_text_of(
    ctx: &egui::Context,
    view: &sync2gether::runtime::View,
    inputs: &mut ui::Inputs,
) -> String {
    let mut text = String::new();
    for _ in 0..3 {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(960.0, 800.0),
                )),
                ..Default::default()
            },
            |root| {
                let _ = ui::draw_live(root, view, inputs, None);
            },
        );
        text = visible_text(&output.shapes);
        output.textures_delta.clear();
    }
    text
}

#[test]
fn code_entry_validates_joins_and_returns_to_the_code_after_a_refusal() {
    use sync2gether::runtime::{Command, Role, View};
    for light in [false, true] {
        let ctx = pt_br();
        ui::configure_theme(&ctx, light);
        let mut view = View::default();
        let mut inputs = ui::Inputs::default();
        inputs.screen = ui::Screen::Join;
        inputs.code = "4821-gato-limao".into();
        assert!(click_label(&ctx, &view, &mut inputs, "Entrar").is_empty());
        assert!(preparation_text_of(&ctx, &view, &mut inputs).contains("Digite o código completo"));
        inputs.code = " 4821 Gato LUA ".into();
        assert!(matches!(
            click_label(&ctx, &view, &mut inputs, "Entrar").as_slice(),
            [Command::JoinCode { relay, code }]
                if relay == sync2gether::network::relay::DEFAULT_RELAY && code == " 4821 Gato LUA "
        ));
        view.role = Role::Guest;
        view.internet = true;
        let text = preparation_text_of(&ctx, &view, &mut inputs);
        assert_eq!(inputs.screen, ui::Screen::Join);
        assert!(text.contains("Entrando"));
        assert!(!text.contains("Conectando pela internet"));
        view = View {
            error: Some("Código incorreto. Confira as palavras ou peça um código novo.".into()),
            ..Default::default()
        };
        let text = preparation_text_of(&ctx, &view, &mut inputs);
        assert_eq!(inputs.screen, ui::Screen::Join);
        assert_eq!(text.matches("Código incorreto").count(), 1);
        assert!(!text.contains("Entrando"));
        assert_eq!(inputs.code, " 4821 Gato LUA ");
    }
}

#[test]
fn code_screen_opens_from_home_and_leaving_it_does_not_repeat_the_refusal() {
    use sync2gether::runtime::{Command, Role, View};
    let ctx = pt_br();
    ui::configure_theme(&ctx, false);
    let mut view = View::default();
    let mut inputs = ui::Inputs::default();
    assert!(click_label(&ctx, &view, &mut inputs, "Entrar com código").is_empty());
    assert_eq!(inputs.screen, ui::Screen::Join);
    inputs.code = "4821-gato-lua".into();
    assert!(matches!(
        click_label(&ctx, &view, &mut inputs, "Entrar").as_slice(),
        [Command::JoinCode { .. }]
    ));
    view.role = Role::Guest;
    assert!(matches!(
        click_label(&ctx, &view, &mut inputs, "Cancelar").as_slice(),
        [Command::Leave]
    ));
    view = View {
        error: Some("Código incorreto. Confira as palavras.".into()),
        ..Default::default()
    };
    let text = preparation_text_of(&ctx, &view, &mut inputs);
    assert_eq!(inputs.screen, ui::Screen::Join);
    assert_eq!(text.matches("Código incorreto").count(), 1);
    assert!(click_label(&ctx, &view, &mut inputs, "Voltar").is_empty());
    assert_eq!(inputs.screen, ui::Screen::Home);
    let text = preparation_text_of(&ctx, &view, &mut inputs);
    assert!(!text.contains("Código incorreto"));
    view.error = Some("Não foi possível abrir o arquivo.".into());
    let text = preparation_text_of(&ctx, &view, &mut inputs);
    assert!(text.contains("Não foi possível abrir o arquivo."));
}

#[test]
fn code_field_accepts_enter_after_typing_in_the_same_frame() {
    use sync2gether::runtime::{Command, View};
    let ctx = pt_br();
    let view = View::default();
    let mut inputs = ui::Inputs::default();
    inputs.screen = ui::Screen::Join;
    preparation_text_of(&ctx, &view, &mut inputs);
    ctx.memory_mut(|memory| memory.request_focus(egui::Id::new("room_code")));
    let mut actions = Vec::new();
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(960.0, 800.0),
            )),
            events: vec![
                egui::Event::Text("4821-gato-lua".into()),
                key(egui::Key::Enter),
            ],
            ..Default::default()
        },
        |root| {
            actions = ui::draw_live(root, &view, &mut inputs, None);
        },
    );
    output.textures_delta.clear();
    assert!(
        matches!(actions.as_slice(), [Command::JoinCode { code, .. }] if code == "4821-gato-lua")
    );
}

#[test]
fn internet_room_invites_with_the_code_and_never_with_addresses() {
    use sync2gether::runtime::{Role, View};
    for size in [[480.0, 480.0], [720.0, 540.0], [960.0, 640.0]] {
        for light in [false, true] {
            let mut view = View {
                role: Role::Host,
                internet: true,
                room_address: Some("192.168.1.10:7842".parse().unwrap()),
                ..Default::default()
            };
            let text = preparation_frame(&view, size, light);
            assert!(text.contains("Gerando o código"));
            view.room_code = Some("4821-gato-lua".into());
            view.relay_offline = true;
            let text = preparation_frame(&view, size, light);
            assert!(text.contains("Envie este código"));
            assert!(text.contains("4821-gato-lua"));
            assert!(text.contains("Copiar código"));
            assert!(text.contains("Sem contato com o servidor"));
            assert!(!text.contains("192.168.1.10"));
        }
    }
}

#[test]
fn advanced_network_settings_reveal_the_relay_and_validate_it() {
    let ctx = pt_br();
    let view = sync2gether::runtime::View::default();
    let mut inputs = ui::Inputs::default();
    let _ = click_preparation_widget(&ctx, &view, &mut inputs, "Configurações");
    let text = preparation_text_of(&ctx, &view, &mut inputs);
    assert!(text.contains("Opções avançadas de rede"));
    assert!(!text.contains("Servidor das salas"));
    inputs.lan = true;
    inputs.relay = "relay inválido".into();
    let text = preparation_text_of(&ctx, &view, &mut inputs);
    assert!(text.contains("Servidor das salas pela internet"));
    assert!(text.contains(sync2gether::i18n::text().errors.relay_format));
}

#[test]
fn mismatch_says_it_once_and_the_main_button_changes_the_local_file() {
    use sync2gether::runtime::{Command, Role, View};
    for light in [false, true] {
        let ctx = pt_br();
        ui::configure_theme(&ctx, light);
        let mut inputs = ui::Inputs::default();
        let view = View {
            role: Role::Guest,
            connected: true,
            file: Some("Meu.mkv".into()),
            peer_file: Some("Outro.mp4".into()),
            verified: true,
            peer_verified: true,
            peer_ready: true,
            ..Default::default()
        };
        let text = preparation_frame(&view, [960.0, 800.0], light);
        assert_eq!(text.matches("As cópias são diferentes").count(), 1);
        assert!(text.contains("Escolham arquivos com o mesmo conteúdo"));
        assert!(!text.contains("Conferido"));
        assert!(!text.contains("Começar a assistir"));
        assert!(matches!(
            click_label(&ctx, &view, &mut inputs, "Trocar meu arquivo").as_slice(),
            [Command::Open]
        ));
    }
}

#[test]
fn host_room_shows_the_invite_until_someone_joins_then_the_film_step() {
    use sync2gether::runtime::{Role, View};
    let mut view = View {
        role: Role::Host,
        internet: true,
        room_code: Some("4821-gato-lua".into()),
        ..Default::default()
    };
    for size in [[480.0, 480.0], [960.0, 640.0]] {
        let text = preparation_frame(&view, size, false);
        assert!(!text.contains("sperando alguém entrar"));
        assert!(!text.contains("Escolher meu filme"));
        assert!(text.contains("Copiar código"));
        assert!(!text.contains("Escolham o mesmo filme"));
        assert!(!text.contains("Começar a assistir"));
    }
    let ctx = pt_br();
    let mut inputs = ui::Inputs::default();
    let output = click_preparation_widget(&ctx, &view, &mut inputs, "Copiar código");
    assert!(output.platform_output.commands.iter().any(
        |command| matches!(command, egui::OutputCommand::CopyText(code) if code == "4821-gato-lua")
    ));
    view.connected = true;
    view.peer_name = Some("Ana".into());
    let text = preparation_frame(&view, [960.0, 640.0], false);
    assert!(text.contains("Escolham o mesmo filme"));
    assert!(!text.contains("sperando alguém entrar"));
    assert!(text.contains("4821-gato-lua"));
}

fn click_accessible(
    ctx: &egui::Context,
    view: &sync2gether::runtime::View,
    inputs: &mut ui::Inputs,
    label: &str,
    size: [f32; 2],
) -> Vec<sync2gether::runtime::Command> {
    ctx.enable_accesskit();
    let frame = |inputs: &mut ui::Inputs, events| {
        let mut actions = Vec::new();
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())),
                events,
                ..Default::default()
            },
            |root| actions = ui::draw_live(root, view, inputs, None),
        );
        (output, actions)
    };
    let mut position = None;
    for _ in 0..3 {
        let (mut output, actions) = frame(inputs, vec![]);
        assert!(actions.is_empty());
        for (_, node) in &output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
        {
            if node.label() == Some(label) {
                let b = node.bounds().expect("accessible control must have bounds");
                position = Some(egui::pos2(
                    ((b.x0 + b.x1) * 0.5) as f32,
                    ((b.y0 + b.y1) * 0.5) as f32,
                ));
            }
        }
        output.textures_delta.clear();
    }
    let position = position.unwrap_or_else(|| panic!("accessible control not found: {label}"));
    let mut commands = Vec::new();
    for pressed in [true, false] {
        let (mut output, actions) = frame(
            inputs,
            vec![
                egui::Event::PointerMoved(position),
                egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        output.textures_delta.clear();
        commands.extend(actions);
    }
    commands
}

#[test]
fn back_arrow_leaves_the_room_and_asks_first_when_someone_is_there() {
    use sync2gether::{
        player::Status,
        runtime::{Command, Role, View},
    };
    for light in [false, true] {
        for size in [[480.0, 480.0], [960.0, 640.0]] {
            let ctx = pt_br();
            ui::configure_theme(&ctx, light);
            let mut inputs = ui::Inputs::default();
            let mut view = View {
                role: Role::Host,
                internet: true,
                room_code: Some("4821-gato-lua".into()),
                ..Default::default()
            };
            assert!(matches!(
                click_accessible(&ctx, &view, &mut inputs, "Encerrar sala", size).as_slice(),
                [Command::Leave]
            ));
            view.connected = true;
            view.peer_name = Some("Ana".into());
            assert!(click_accessible(&ctx, &view, &mut inputs, "Encerrar sala", size).is_empty());
            assert!(inputs.confirm_leave);
            let text = preparation_text_of(&ctx, &view, &mut inputs);
            assert!(
                text.contains("Encerrar a sala?") && text.contains("a conexão com Ana termina")
            );
            assert!(
                click_label_at_size(&ctx, &view, &mut inputs, "Continuar na sala", size).is_empty()
            );
            assert!(!inputs.confirm_leave);
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())),
                    events: vec![key(egui::Key::Escape)],
                    ..Default::default()
                },
                |root| assert!(ui::draw_live(root, &view, &mut inputs, None).is_empty()),
            );
            output.textures_delta.clear();
            assert!(inputs.confirm_leave);
            assert!(matches!(
                click_label_at_size(&ctx, &view, &mut inputs, "Encerrar", size).as_slice(),
                [Command::Leave]
            ));
            assert!(!inputs.confirm_leave);
            view.role = Role::Guest;
            view.watching = true;
            view.player = Status {
                loaded: true,
                paused: true,
                duration: 120.0,
                ..Default::default()
            };
            assert!(click_accessible(&ctx, &view, &mut inputs, "Sair da sala", size).is_empty());
            let text = preparation_text_of(&ctx, &view, &mut inputs);
            assert!(text.contains("Sair da sala?"));
            assert!(matches!(
                click_label_at_size(&ctx, &view, &mut inputs, "Sair", size).as_slice(),
                [Command::Leave]
            ));
        }
    }
}

#[test]
fn wide_player_volume_bar_sets_the_level_and_the_icon_mutes_locally() {
    use sync2gether::{
        player::Status,
        runtime::{Command, Role, View},
    };
    let ctx = pt_br();
    ui::configure_theme(&ctx, false);
    let mut inputs = ui::Inputs::default();
    let view = View {
        role: Role::Guest,
        connected: true,
        watching: true,
        player: Status {
            loaded: true,
            paused: true,
            duration: 120.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let size = [960.0, 640.0];
    let commands = click_accessible(&ctx, &view, &mut inputs, "Volume neste PC", size);
    assert!(matches!(commands.as_slice(), [Command::Volume(level)] if (*level - 50.0).abs() < 2.0));
    let level = inputs.volume;
    let commands = click_accessible(&ctx, &view, &mut inputs, "Volume · M para silenciar", size);
    assert!(matches!(commands.as_slice(), [Command::Volume(level)] if *level == 0.0));
    assert!(!egui::Popup::is_any_open(&ctx));
    let commands = click_accessible(&ctx, &view, &mut inputs, "Volume · M para silenciar", size);
    assert!(matches!(commands.as_slice(), [Command::Volume(restored)] if *restored == level));
}

#[test]
fn p2p_streaming_strip_renders_and_emits_commands_without_overflow() {
    use sync2gether::{
        runtime::{Command, Role, View},
        stream::{BitrateAdvice, StreamPhase, StreamTelemetry},
    };
    let mut view = View {
        role: Role::Guest,
        connected: true,
        peer_name: Some("Anfitrião".into()),
        peer_file: Some("Filme.1080p.mkv".into()),
        peer_verified: true,
        peer_ready: true,
        can_stream: true,
        ..Default::default()
    };
    let _ = preparation_frame(&view, [480.0, 560.0], false);
    for size in [[640.0, 640.0], [960.0, 720.0]] {
        let text = preparation_frame(&view, size, false);
        assert!(text.contains("Assistir por streaming P2P"));
    }
    let ctx = pt_br();
    ui::configure_theme(&ctx, false);
    let mut inputs = ui::Inputs::default();
    let actions = click_label_at_size(
        &ctx,
        &view,
        &mut inputs,
        "Assistir por streaming P2P",
        [960.0, 720.0],
    );
    assert!(matches!(actions.as_slice(), [Command::StartStream]));

    view.can_stream = false;
    view.file = Some("Filme.1080p.mkv".into());
    view.stream = StreamTelemetry {
        active: true,
        is_sender: false,
        phase: StreamPhase::Streaming,
        link_bps: Some(45_000_000),
        file_bitrate_bps: Some(8_000_000),
        transfer_bps: 22_000_000,
        cached_bytes: 500_000_000,
        total_bytes: 1_000_000_000,
        buffered_ahead_bytes: 20_000_000,
        chunks_cached: 2000,
        chunks_total: 4000,
        advice: BitrateAdvice::Ready,
        ..Default::default()
    };
    let text = preparation_frame(&view, [960.0, 720.0], true);
    assert!(text.contains("Recebendo direto (P2P cifrado)"));
    assert!(text.contains("50% em cache"));
    assert!(text.contains("Conexão folgada"));
    let actions = click_label_at_size(&ctx, &view, &mut inputs, "Parar", [960.0, 720.0]);
    assert!(matches!(actions.as_slice(), [Command::StopStream]));
}

#[test]
fn streaming_is_an_invite_from_the_host_and_a_request_from_the_guest() {
    use sync2gether::{
        runtime::{Command, Role, View},
        stream::{StreamPhase, StreamTelemetry},
    };
    let ctx = pt_br();
    ui::configure_theme(&ctx, false);
    let mut inputs = ui::Inputs::default();
    let size = [960.0, 720.0];
    let mut host = View {
        role: Role::Host,
        connected: true,
        peer_name: Some("Ana".into()),
        file: Some("Filme.mkv".into()),
        verified: true,
        can_stream: true,
        ..Default::default()
    };
    let invite = "Convidar para assistir por streaming";
    let actions = click_label_at_size(&ctx, &host, &mut inputs, invite, size);
    assert!(matches!(actions.as_slice(), [Command::StartStream]));

    host.stream_invite = true;
    let text = preparation_frame(&host, size, false);
    assert!(text.contains("Convite enviado. O envio começa quando Ana aceitar."));
    let actions = click_label_at_size(&ctx, &host, &mut inputs, "Cancelar convite", size);
    assert!(matches!(actions.as_slice(), [Command::StopStream]));

    host.stream_invite = false;
    host.stream = StreamTelemetry {
        active: true,
        is_sender: true,
        phase: StreamPhase::Offering,
        ..Default::default()
    };
    let text = preparation_frame(&host, size, false);
    assert!(text.contains("Ana pediu para assistir por streaming. Preparando"));
    host.stream.phase = StreamPhase::Streaming;
    let text = preparation_frame(&host, size, false);
    assert!(text.contains("Enviando o filme para Ana"));
    let actions = click_label_at_size(&ctx, &host, &mut inputs, "Parar", size);
    assert!(matches!(actions.as_slice(), [Command::StopStream]));

    let mut guest = View {
        role: Role::Guest,
        connected: true,
        peer_name: Some("Ana".into()),
        peer_file: Some("Filme.mkv".into()),
        peer_verified: true,
        can_stream: true,
        stream_invite: true,
        ..Default::default()
    };
    let text = preparation_frame(&guest, size, false);
    assert!(text.contains("Ana convidou você para assistir por streaming."));

    guest.can_stream = false;
    guest.stream_invite = false;
    guest.peer_web = true;
    let text = preparation_frame(&guest, size, false);
    assert!(text.contains("Esta sala foi criada no navegador."));
    assert!(!text.contains("Assistir por streaming P2P"));
}

#[test]
fn an_outdated_partner_gets_an_explanation_instead_of_a_streaming_button() {
    use sync2gether::runtime::{Role, View};
    let size = [960.0, 800.0];
    let host = View {
        role: Role::Host,
        connected: true,
        peer_name: Some("Ana".into()),
        file: Some("Filme.mkv".into()),
        verified: true,
        peer_outdated: true,
        ..Default::default()
    };
    let guest = View {
        role: Role::Guest,
        peer_file: Some("Filme.mkv".into()),
        peer_verified: true,
        file: None,
        verified: false,
        ..host.clone()
    };
    for mut view in [host, guest] {
        let text = preparation_frame(&view, size, false);
        assert!(text.contains("Ana está com uma versão antiga do sync2gether"));
        assert!(!text.contains("Convidar para assistir por streaming"));
        view.matched = true;
        let text = preparation_frame(&view, size, false);
        assert!(!text.contains("versão antiga"));
    }
}

#[test]
fn pasting_the_room_link_fills_the_code_field() {
    use sync2gether::runtime::View;
    let ctx = pt_br();
    let view = View::default();
    let mut inputs = ui::Inputs::default();
    inputs.screen = ui::Screen::Join;
    preparation_text_of(&ctx, &view, &mut inputs);
    ctx.memory_mut(|memory| memory.request_focus(egui::Id::new("room_code")));
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(960.0, 800.0),
            )),
            events: vec![egui::Event::Paste(
                "https://assistir.example/#4821-gato-lua".into(),
            )],
            ..Default::default()
        },
        |root| {
            let _ = ui::draw_live(root, &view, &mut inputs, None);
        },
    );
    output.textures_delta.clear();
    assert_eq!(inputs.code, "4821-gato-lua");
}

#[test]
fn p2p_preparation_card_and_player_buffering_overlay_render_cleanly() {
    use sync2gether::{
        player::Status,
        protocol::StreamProgress,
        runtime::{Command, Role, View},
        stream::{StreamPhase, StreamTelemetry},
    };
    let host_prep = View {
        role: Role::Host,
        connected: true,
        peer_name: Some("Ana".into()),
        file: Some("Filme.mkv".into()),
        verified: true,
        peer_file: Some("Filme.mkv".into()),
        peer_verified: true,
        peer_blocked: true,
        peer_buffering: true,
        peer_streaming: true,
        matched: true,
        stream: StreamTelemetry {
            active: true,
            is_sender: true,
            phase: StreamPhase::Streaming,
            total_bytes: 1_000_000_000,
            ..Default::default()
        },
        peer_stream: Some(StreamProgress {
            cached_bytes: 180_000_000,
            total_bytes: 1_000_000_000,
            transfer_bps: 12_400_000,
            link_bps: Some(15_000_000),
            buffered_ahead_bytes: 10_000_000,
            reconnecting: false,
            complete: false,
            cached_ranges: vec![(0, 180), (500, 560)],
        }),
        ..Default::default()
    };
    let _ = preparation_frame(&host_prep, [480.0, 480.0], false);
    for size in [[720.0, 540.0], [960.0, 640.0]] {
        let text = preparation_frame(&host_prep, size, false);
        assert!(text.contains("Carregando streaming P2P"));
        assert!(!text.contains("Player indisponível"));
        assert!(!text.contains("Conteúdo diferente"));
    }

    let mut host_ready = host_prep.clone();
    host_ready.peer_blocked = false;
    host_ready.peer_buffering = false;
    host_ready.peer_ready = true;
    host_ready.ready = true;
    let text = preparation_frame(&host_ready, [960.0, 640.0], false);
    assert!(text.contains("Via streaming P2P"));
    assert!(text.contains("18% em cache"));

    let host_watching_buffering = View {
        role: Role::Host,
        connected: true,
        watching: true,
        peer_name: Some("Ana".into()),
        file: Some("Filme.mkv".into()),
        matched: true,
        peer_buffering: true,
        waiting_buffer: true,
        peer_streaming: true,
        player: Status {
            loaded: true,
            paused: true,
            position: 600.0,
            duration: 5400.0,
            ..Default::default()
        },
        stream: StreamTelemetry {
            active: true,
            is_sender: true,
            phase: StreamPhase::Streaming,
            file_bitrate_bps: Some(8_000_000),
            total_bytes: 1_000_000_000,
            ..Default::default()
        },
        peer_stream: host_prep.peer_stream.clone(),
        ..Default::default()
    };
    for size in [[480.0, 480.0], [720.0, 540.0], [960.0, 640.0]] {
        let ctx = pt_br();
        ui::configure_theme(&ctx, false);
        let mut inputs = ui::Inputs::default();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())),
                ..Default::default()
            },
            |root| {
                assert!(
                    ui::draw_live(root, &host_watching_buffering, &mut inputs, None).is_empty()
                );
                assert!(root.min_rect().width() <= size[0] + 1.0);
            },
        );
        let text = visible_text(&output.shapes);
        output.textures_delta.clear();
        assert!(inputs.player.controls_visible);
        assert!(text.contains("Aguardando Ana carregar o vídeo"));
        assert!(text.contains("18% em cache"));
        assert!(text.contains("12.4 Mbps"));
    }

    let ctx = pt_br();
    ui::configure_theme(&ctx, false);
    let mut inputs = ui::Inputs::default();
    let card_click_actions = click_label_at_size(
        &ctx,
        &host_watching_buffering,
        &mut inputs,
        "Aguardando Ana carregar o vídeo…",
        [720.0, 540.0],
    );
    assert!(
        card_click_actions.is_empty(),
        "clicking the loading card body must not toggle playback or cancel waiting_buffer"
    );

    let guest_error_watching = View {
        role: Role::Guest,
        connected: true,
        watching: true,
        can_stream: true,
        peer_name: Some("Pedro".into()),
        file: Some("Filme.mkv".into()),
        matched: true,
        player: Status {
            loaded: true,
            paused: true,
            position: 600.0,
            duration: 5400.0,
            ..Default::default()
        },
        stream: StreamTelemetry {
            active: false,
            is_sender: false,
            phase: StreamPhase::Error("A conexão P2P direta foi interrompida.".into()),
            cached_bytes: 180_000_000,
            total_bytes: 1_000_000_000,
            cached_ranges: vec![(0, 180)],
            ..Default::default()
        },
        ..Default::default()
    };
    let ctx = pt_br();
    ui::configure_theme(&ctx, false);
    let mut inputs = ui::Inputs::default();
    let actions = click_label_at_size(
        &ctx,
        &guest_error_watching,
        &mut inputs,
        "Reconectar P2P",
        [720.0, 540.0],
    );
    assert!(matches!(actions.as_slice(), [Command::StartStream]));
}

fn review_frame(
    ctx: &egui::Context,
    view: &sync2gether::runtime::View,
    inputs: &mut ui::Inputs,
    size: [f32; 2],
    events: Vec<egui::Event>,
) -> (Vec<sync2gether::runtime::Command>, egui::FullOutput) {
    let mut actions = Vec::new();
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())),
            events,
            ..Default::default()
        },
        |root| {
            actions = ui::draw_live(root, view, inputs, None);
        },
    );
    output.textures_delta.clear();
    (actions, output)
}

fn focused_label(output: &mut egui::FullOutput) -> Option<String> {
    let update = output.platform_output.accesskit_update.take()?;
    update
        .nodes
        .iter()
        .find(|(id, _)| *id == update.focus)
        .and_then(|(_, node)| node.label().map(str::to_owned))
}

fn accessible_rect(output: &mut egui::FullOutput, label: &str) -> egui::Rect {
    let update = output.platform_output.accesskit_update.take().unwrap();
    let bounds = update
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some(label))
        .and_then(|(_, node)| node.bounds())
        .unwrap_or_else(|| panic!("no accessible bounds: {label}"));
    egui::Rect::from_min_max(
        egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
        egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
    )
}

fn tab_to(
    ctx: &egui::Context,
    view: &sync2gether::runtime::View,
    inputs: &mut ui::Inputs,
    size: [f32; 2],
    label: &str,
) {
    for _ in 0..40 {
        review_frame(ctx, view, inputs, size, vec![key(egui::Key::Tab)]);
        let (_, mut output) = review_frame(ctx, view, inputs, size, vec![]);
        if focused_label(&mut output).as_deref() == Some(label) {
            return;
        }
    }
    panic!("focus never reached: {label}");
}

fn count_focus_rings(shape: &egui::Shape) -> usize {
    match shape {
        egui::Shape::Rect(rect) if rect.stroke.width == 2.0 => 1,
        egui::Shape::Vec(shapes) => shapes.iter().map(count_focus_rings).sum(),
        _ => 0,
    }
}

fn paused_player_view() -> sync2gether::runtime::View {
    sync2gether::runtime::View {
        watching: true,
        player: sync2gether::player::Status {
            loaded: true,
            paused: true,
            duration: 120.0,
            position: 30.0,
            ..Default::default()
        },
        ..Default::default()
    }
}

#[test]
fn focused_volume_bar_takes_the_arrows_without_seeking() {
    use sync2gether::runtime::Command;
    const VOLUME: &str = "Volume neste PC";
    let size = [1000.0, 640.0];
    for fullscreen in [false, true] {
        let ctx = pt_br();
        ctx.enable_accesskit();
        ui::configure_theme(&ctx, false);
        let view = paused_player_view();
        let mut inputs = ui::Inputs::default();
        inputs.player.fullscreen = fullscreen;
        tab_to(&ctx, &view, &mut inputs, size, VOLUME);
        review_frame(&ctx, &view, &mut inputs, size, vec![]);
        for (pressed, expected) in [
            (egui::Key::ArrowLeft, Some(95.0)),
            (egui::Key::ArrowLeft, Some(90.0)),
            (egui::Key::ArrowRight, Some(95.0)),
            (egui::Key::ArrowRight, Some(100.0)),
            (egui::Key::ArrowRight, None),
        ] {
            let (actions, _) = review_frame(&ctx, &view, &mut inputs, size, vec![key(pressed)]);
            match expected {
                Some(volume) => assert!(
                    matches!(actions.as_slice(), [Command::Volume(v)] if *v == volume),
                    "fullscreen {fullscreen}"
                ),
                None => assert!(actions.is_empty(), "fullscreen {fullscreen}"),
            }
            let (_, mut output) = review_frame(&ctx, &view, &mut inputs, size, vec![]);
            assert_eq!(focused_label(&mut output).as_deref(), Some(VOLUME));
        }
    }
}

#[test]
fn volume_bar_shows_a_hand_cursor() {
    let size = [1000.0, 640.0];
    let ctx = pt_br();
    ctx.enable_accesskit();
    ui::configure_theme(&ctx, false);
    let view = paused_player_view();
    let mut inputs = ui::Inputs::default();
    review_frame(&ctx, &view, &mut inputs, size, vec![]);
    let (_, mut output) = review_frame(&ctx, &view, &mut inputs, size, vec![]);
    let bar = accessible_rect(&mut output, "Volume neste PC");
    let moved = vec![egui::Event::PointerMoved(bar.center())];
    review_frame(&ctx, &view, &mut inputs, size, moved);
    let (_, output) = review_frame(&ctx, &view, &mut inputs, size, vec![]);
    assert_eq!(
        output.platform_output.cursor_icon,
        egui::CursorIcon::PointingHand
    );
}

#[test]
fn keyboard_focus_is_distinct_from_the_active_subtitle_state() {
    use sync2gether::player::{Track, TrackKind};
    const CAPTIONS: &str = "Áudio e legendas";
    let size = [1000.0, 640.0];
    let ctx = pt_br();
    ctx.enable_accesskit();
    ui::configure_theme(&ctx, false);
    let mut view = paused_player_view();
    view.player.tracks = vec![Track {
        id: 3,
        kind: TrackKind::Subtitle,
        title: Some("Legenda de teste".into()),
        language: None,
        selected: true,
    }];
    let mut inputs = ui::Inputs::default();
    let (_, unfocused) = review_frame(&ctx, &view, &mut inputs, size, vec![]);
    let rings = |output: &egui::FullOutput| {
        output
            .shapes
            .iter()
            .map(|clipped| count_focus_rings(&clipped.shape))
            .sum::<usize>()
    };
    assert_eq!(rings(&unfocused), 0);
    tab_to(&ctx, &view, &mut inputs, size, CAPTIONS);
    let (_, focused) = review_frame(&ctx, &view, &mut inputs, size, vec![]);
    assert_eq!(rings(&focused), 1);
}

#[test]
fn file_name_shows_keyboard_focus() {
    use sync2gether::runtime::{Role, View};
    const MENU: &str = "Copiar nome do seu arquivo";
    let size = [1000.0, 760.0];
    let ctx = pt_br();
    ctx.enable_accesskit();
    ui::configure_theme(&ctx, false);
    let view = View {
        role: Role::Host,
        connected: true,
        file: Some("Filme de teste.mkv".into()),
        verified: true,
        player: sync2gether::player::Status {
            loaded: true,
            paused: true,
            duration: 120.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut inputs = ui::Inputs::default();
    tab_to(&ctx, &view, &mut inputs, size, MENU);
    let (_, focused) = review_frame(&ctx, &view, &mut inputs, size, vec![]);
    let rings: usize = focused
        .shapes
        .iter()
        .map(|clipped| count_focus_rings(&clipped.shape))
        .sum();
    assert_eq!(rings, 1);
}

#[test]
fn narrow_player_controls_keep_the_wide_bottom_margin() {
    const FULLSCREEN: &str = "Tela cheia · F";
    let bottom_gap = |width: f32| {
        let size = [width, 640.0];
        let ctx = pt_br();
        ctx.enable_accesskit();
        ui::configure_theme(&ctx, false);
        let view = paused_player_view();
        let mut inputs = ui::Inputs::default();
        review_frame(&ctx, &view, &mut inputs, size, vec![]);
        let (_, mut output) = review_frame(&ctx, &view, &mut inputs, size, vec![]);
        640.0 - accessible_rect(&mut output, FULLSCREEN).bottom()
    };
    assert!((bottom_gap(480.0) - bottom_gap(1000.0)).abs() < 1.0);
}

#[test]
fn rejected_command_line_code_is_visible_on_the_code_screen() {
    use sync2gether::runtime::View;
    let code_hint = Language::PtBr.strings().errors.code_hint;
    let ctx = pt_br();
    ui::configure_theme(&ctx, false);
    let view = View {
        error: Some(code_hint.into()),
        ..Default::default()
    };
    let mut inputs = ui::Inputs::default();
    inputs.screen = ui::Screen::Join;
    inputs.code = "123".into();
    inputs.code_entry = true;
    inputs.joining = true;
    let text = preparation_text_of(&ctx, &view, &mut inputs);
    assert_eq!(inputs.screen, ui::Screen::Join);
    assert!(text.contains(code_hint));
}

fn demo_frame(
    ctx: &egui::Context,
    state: &mut sync2gether::model::SessionState,
    inputs: &mut ui::Inputs,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    use sync2gether::model::Action;
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(960.0, 640.0),
            )),
            events,
            ..Default::default()
        },
        |root| {
            for Action::SetDemoState(next) in ui::draw_with_inputs(root, *state, true, inputs) {
                *state = next;
            }
        },
    );
    output.textures_delta.clear();
    output
}

fn demo_click(
    ctx: &egui::Context,
    state: &mut sync2gether::model::SessionState,
    inputs: &mut ui::Inputs,
    label: &str,
) {
    let position = demo_frame(ctx, state, inputs, vec![])
        .shapes
        .iter()
        .find_map(|shape| find_label(&shape.shape, label))
        .unwrap_or_else(|| panic!("label not found: {label}"));
    for pressed in [true, false] {
        let events = vec![
            egui::Event::PointerMoved(position),
            egui::Event::PointerButton {
                pos: position,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        demo_frame(ctx, state, inputs, events);
    }
}

#[test]
fn leaving_the_connecting_demo_does_not_read_as_a_refused_code() {
    use sync2gether::model::SessionState;
    for (target, screen) in [
        (SessionState::Idle, ui::Screen::Home),
        (SessionState::PendingApproval, ui::Screen::Preparation),
    ] {
        let ctx = pt_br();
        ui::configure_theme(&ctx, false);
        let mut inputs = ui::Inputs::default();
        let mut state = SessionState::Connecting;
        let current = state.label(Language::PtBr.strings());
        demo_click(&ctx, &mut state, &mut inputs, current);
        demo_click(
            &ctx,
            &mut state,
            &mut inputs,
            target.label(Language::PtBr.strings()),
        );
        assert_eq!(state, target);
        for _ in 0..2 {
            demo_frame(&ctx, &mut state, &mut inputs, vec![]);
        }
        assert_eq!(inputs.screen, screen);
    }
}

fn portuguese_leftovers(text: &str) -> Vec<String> {
    let text = text.replace("Português", "").replace("4821-gato-lua", "");
    let mut found: Vec<String> = text
        .chars()
        .filter(|c| "ãõçáéíóúâêôàÃÕÇÁÉÍÓÚÂÊÔ".contains(*c))
        .map(|c| c.to_string())
        .collect();
    for word in [
        " de ",
        " da ",
        " do ",
        " para ",
        "Sala",
        "arquivo",
        "Você",
        "Entrar",
        "Criar",
        "Voltar",
        "Sair",
        "Pausado",
        "Conectando",
        "Aguardando",
    ] {
        if text.contains(word) {
            found.push(word.to_owned());
        }
    }
    found.sort();
    found.dedup();
    found
}

#[test]
fn english_interface_has_no_untranslated_portuguese_in_any_demo_scenario() {
    for light in [false, true] {
        for size in [[480.0, 480.0], [960.0, 640.0]] {
            for state in SessionState::ALL {
                for room_panel in [false, true] {
                    let ctx = context(Language::En);
                    ui::configure_theme(&ctx, light);
                    let mut inputs = ui::Inputs::default();
                    let mut text = String::new();
                    for _ in 0..3 {
                        inputs.room_panel = room_panel;
                        let mut output = ctx.run_ui(
                            egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    size.into(),
                                )),
                                ..Default::default()
                            },
                            |root| {
                                let _ = ui::draw_with_inputs(root, state, true, &mut inputs);
                            },
                        );
                        text = visible_text(&output.shapes);
                        output.textures_delta.clear();
                    }
                    let leftovers = portuguese_leftovers(&text);
                    assert!(
                        leftovers.is_empty(),
                        "{state:?} at {size:?}, room_panel={room_panel}: {leftovers:?}\n{text}"
                    );
                }
            }
        }
    }
}

#[test]
fn settings_switch_the_language_immediately_and_ask_the_runtime_to_keep_it() {
    use sync2gether::runtime::{Command, View};
    let view = View::default();
    let ctx = context(Language::En);
    let mut inputs = ui::Inputs::default();
    let _ = click_preparation_widget(&ctx, &view, &mut inputs, "Settings");
    let text = preparation_text_of(&ctx, &view, &mut inputs);
    assert!(text.contains("Language") && text.contains("English") && text.contains("Português"));
    assert!(portuguese_leftovers(&text).is_empty(), "{text}");
    ctx.enable_accesskit();
    let mut position = None;
    for _ in 0..2 {
        let (output, _) = preparation_output(&ctx, &view, &mut inputs, vec![]);
        for (_, node) in output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
        {
            if node.label() == Some("Português") {
                let bounds = node.bounds().unwrap();
                position = Some(egui::pos2(
                    ((bounds.x0 + bounds.x1) * 0.5) as f32,
                    ((bounds.y0 + bounds.y1) * 0.5) as f32,
                ));
            }
        }
    }
    let position = position.expect("language option is accessible");
    let event = |pressed| egui::Event::PointerButton {
        pos: position,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let (_, actions) = preparation_output(
        &ctx,
        &view,
        &mut inputs,
        vec![egui::Event::PointerMoved(position), event(true)],
    );
    assert!(actions.is_empty());
    let (_, actions) = preparation_output(&ctx, &view, &mut inputs, vec![event(false)]);
    assert!(matches!(
        actions.as_slice(),
        [Command::SetLanguage(Language::PtBr)]
    ));
    assert_eq!(ui::language(&ctx), Language::PtBr);
    let text = preparation_text_of(&ctx, &view, &mut inputs);
    assert!(
        text.contains("Idioma") && text.contains("Aparência"),
        "{text}"
    );
    assert!(!text.contains("Appearance"));
}
