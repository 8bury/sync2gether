use serde::Serialize;
pub use sync2gether_core::driver::PlayerStatus;
use sync2gether_core::{
    code::Code,
    driver::PlayerCommand,
    guest::{GuestCore, GuestNotice, GuestOutput},
    link::{GuestEvent as Event, GuestLink as Link, RETRY_MS},
    protocol::{
        Control, Media, Message, Presence, Side, Snapshot, StreamProgress, Verification,
        WebStreamAnswer, WebStreamOffer,
    },
    subtitle::SubtitleAssembler,
};

pub const HEARTBEAT_MS: f64 = 200.0;
pub const CORRECT_MS: f64 = 20.0;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Command {
    Connect {
        at: f64,
    },
    Close,
    Prepare {
        token: u64,
        position: f64,
    },
    Schedule {
        token: u64,
        at: f64,
    },
    Pause {
        paused: bool,
    },
    Seek {
        position: f64,
    },
    Speed {
        speed: f64,
    },
    StreamAnswer {
        answer: Box<WebStreamAnswer>,
    },
    StreamStopped {
        id: u64,
        ended: bool,
    },
    SubtitleReceived {
        name: String,
        vtt: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        track: Option<u8>,
    },
    SubtitleCleared,
    SubtitleFailed {
        track: u8,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct View {
    pub code: String,
    pub connected: bool,
    pub reconnecting: bool,
    pub ended: bool,
    pub peer: Option<String>,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub clock_ready: bool,
    pub rtt_ms: f64,
    pub host_media: Option<Media>,
    pub host_file_name: Option<String>,
    pub host_duration: f64,
    pub host_ready: bool,
    pub host_loading: bool,
    pub host_buffering: bool,
    pub host_blocked: bool,
    pub host_web_stream: bool,
    pub host_web_remux: bool,
    pub stream_invite: bool,
    pub host_position: Option<f64>,
    pub guest_media: Option<Media>,
    pub guest_file_name: Option<String>,
    pub matched: bool,
    pub mismatch: bool,
    pub paused: bool,
    pub paused_by: Option<Side>,
    pub playing: bool,
    pub position: f64,
    pub buffered_until: f64,
    pub loaded: bool,
    pub watching: bool,
    pub ready: bool,
    pub blocked: bool,
    pub buffering: bool,
    pub waiting_buffer: bool,
    pub preparing: bool,
    pub scheduled: bool,
    pub starting: bool,
    pub peer_left: bool,
    pub scheduled_start_ms: Option<f64>,
    pub drift_ms: Option<f64>,
    pub generation: u64,
}

pub struct Guest {
    link: Link,
    core: GuestCore,
    reconnecting: bool,
    peer: Option<String>,
    notice: Option<String>,
    error: Option<String>,
    last_heartbeat: f64,
    last_correct: f64,
    now: f64,
    commands: Vec<Command>,
    stream: Option<(u64, Option<Media>)>,
    subtitles: SubtitleAssembler,
}

impl Guest {
    pub fn new(code: &str, name: &str) -> Result<Self, String> {
        let code = Code::parse(code)
            .ok_or_else(|| "Link inválido. Peça um link novo para quem criou a sala.".to_owned())?;
        Ok(Self {
            link: Link::new(code, name),
            core: GuestCore::new(true),
            reconnecting: false,
            peer: None,
            notice: None,
            error: None,
            last_heartbeat: f64::NEG_INFINITY,
            last_correct: f64::NEG_INFINITY,
            now: 0.0,
            commands: Vec::new(),
            stream: None,
            subtitles: SubtitleAssembler::default(),
        })
    }

    pub fn start(&mut self, now: f64) {
        self.now = now;
        self.commands.push(Command::Connect { at: now });
    }

    pub fn resume_key(&self) -> Option<[u8; 32]> {
        self.link.key()
    }

    pub fn resume_with(&mut self, key: [u8; 32]) {
        self.link.resume_with(key);
    }

    pub fn take_output(&mut self) -> Vec<u8> {
        self.link.take_output()
    }

    pub fn take_commands(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.commands)
    }

    pub fn socket_open(&mut self, now: f64) {
        self.now = now;
        if self.link.ended() || self.link.open(now).is_err() {
            self.commands.push(Command::Close);
        }
    }

    pub fn socket_data(&mut self, bytes: &[u8], now: f64) {
        self.now = now;
        for event in self.link.receive(bytes, now) {
            self.link_event(event);
        }
        self.tick(now);
    }

    pub fn socket_closed(&mut self, now: f64) {
        self.now = now;
        if let Some(event) = self.link.closed(now) {
            self.link_event(event);
        }
    }

    pub fn tick(&mut self, now: f64) {
        self.now = now;
        if let Some(event) = self.link.tick(now) {
            self.link_event(event);
        }
        if self.core.is_connected() && now - self.last_heartbeat >= HEARTBEAT_MS {
            self.last_heartbeat = now;
            self.core.heartbeat(now);
            self.flush_core();
        }
        self.core.progress(now);
        self.flush_core();
        if now - self.last_correct >= CORRECT_MS {
            self.last_correct = now;
            self.core.correct(now);
            self.flush_core();
        }
    }

    pub fn leave(&mut self, now: f64) {
        self.now = now;
        if self.link.is_open() {
            self.send_raw(Message::Bye);
        }
        self.link.leave();
        self.core.on_disconnected(now);
        let _ = self.core.take_outputs();
        self.commands.push(Command::Pause { paused: true });
        self.commands.push(Command::Close);
    }

    pub fn control(&mut self, control: Control, now: f64) {
        self.now = now;
        self.core.control(control, now);
        self.flush_core();
    }

    pub fn set_media(&mut self, media: Option<Media>, file_name: Option<String>) -> u64 {
        let next = self.core.generation() + 1;
        self.core.set_generation(next);
        let presence = self.core.presence_mut();
        presence.media = media;
        presence.file_name =
            file_name.filter(|name| sync2gether_core::protocol::valid_file_name(name));
        presence.loading = false;
        presence.verification = None;
        self.core.reset_player();
        next
    }

    pub fn set_loading(&mut self, file_name: Option<String>, verification: Option<Verification>) {
        let next = self.core.generation();
        self.core.set_generation(next + 1);
        self.core.set_generation(next);
        let presence = self.core.presence_mut();
        presence.loading = true;
        presence.media = None;
        presence.file_name =
            file_name.filter(|name| sync2gether_core::protocol::valid_file_name(name));
        presence.verification = verification.filter(Verification::valid);
    }

    pub fn generation(&self) -> u64 {
        self.core.generation()
    }

    pub fn player_status(&mut self, status: PlayerStatus, now: f64) {
        self.now = now;
        self.core.player_status(status, now);
        self.flush_core();
    }

    pub fn player_prepared(&mut self, token: u64, now: f64) {
        self.now = now;
        self.core.player_prepared(token, now);
        self.flush_core();
    }

    pub fn player_started(&mut self, token: u64, at: f64, now: f64) {
        self.now = now;
        self.core.player_started(token, at, now);
        self.flush_core();
    }

    pub fn player_missed(&mut self, token: u64, now: f64) {
        self.now = now;
        self.core.player_missed(token, now);
        self.flush_core();
    }

    pub fn player_error(&mut self, error: String, now: f64) {
        self.now = now;
        self.error = Some(error);
        self.core.player_error(now);
        self.flush_core();
    }

    pub fn stream_offer(&mut self, id: u64, sdp: String, now: f64) -> bool {
        self.now = now;
        let offer = WebStreamOffer { id, sdp };
        let host_streams = self
            .core
            .snapshot()
            .is_some_and(|s| s.host.web_stream && s.host.media.is_some());
        if !self.core.is_connected() || !host_streams || !offer.valid() {
            return false;
        }
        self.stream = Some((id, None));
        self.send_raw(Message::WebStreamOffer(Box::new(offer)));
        true
    }

    pub fn stream_started(&mut self, media: Media, file_name: String) -> u64 {
        let generation = self.set_media(Some(media.clone()), Some(file_name));
        if let Some((_, streamed)) = &mut self.stream {
            *streamed = Some(media);
        }
        self.core.presence_mut().streaming = true;
        generation
    }

    pub fn stream_progress(&mut self, progress: StreamProgress) {
        if self.stream.is_some() && progress.valid() {
            self.core.presence_mut().stream_progress = Some(progress);
        }
    }

    pub fn stop_stream(&mut self, now: f64) {
        self.now = now;
        if let Some((id, _)) = self.stream.take() {
            self.send_raw(Message::StreamStop { id, ended: true });
            self.end_stream();
        }
    }

    pub fn request_subtitle(&mut self, track: u8, now: f64) {
        self.now = now;
        if self.core.is_connected() {
            self.send_raw(Message::SubtitleRequest { track });
        }
    }

    fn end_stream(&mut self) {
        let was_streaming = self.core.presence().streaming;
        self.core.presence_mut().streaming = false;
        self.core.presence_mut().stream_progress = None;
        if was_streaming {
            self.set_media(None, None);
        }
    }

    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.core.snapshot()
    }

    pub fn presence(&self) -> &Presence {
        self.core.presence()
    }

    pub fn is_connected(&self) -> bool {
        self.core.is_connected()
    }

    pub fn view(&self) -> View {
        let state = self.core.snapshot();
        let host = state.map(|s| &s.host);
        let clock = self.core.clock();
        let host_now = clock.host_now(self.now);
        let presence = self.core.presence();
        let player = self.core.player();
        let matched =
            state.is_some_and(|s| s.host.media.is_some() && s.host.media == s.guest.media);
        View {
            code: self.link.code().to_string(),
            connected: self.core.is_connected(),
            reconnecting: self.reconnecting,
            ended: self.link.ended(),
            peer: self.peer.clone(),
            error: self.error.clone(),
            notice: self.notice.clone(),
            clock_ready: clock.ready(self.now),
            rtt_ms: clock.rtt_ms,
            host_media: host.and_then(|h| h.media.clone()),
            host_file_name: host.and_then(|h| h.file_name.clone()),
            host_duration: host.map_or(0.0, |h| h.duration),
            host_ready: host.is_some_and(|h| h.ready),
            host_loading: host.is_some_and(|h| h.loading),
            host_buffering: host.is_some_and(|h| h.buffering),
            host_blocked: host.is_some_and(|h| h.blocked),
            host_web_stream: host.is_some_and(|h| h.web_stream),
            host_web_remux: host.is_some_and(|h| h.web_remux),
            stream_invite: host.is_some_and(|h| h.stream_invite),
            host_position: host
                .and_then(|h| h.playback.as_ref())
                .zip(host_now)
                .map(|(p, now)| p.position_at(now)),
            guest_media: presence.media.clone(),
            guest_file_name: presence.file_name.clone(),
            matched,
            mismatch: host.is_some_and(|h| {
                h.media.is_some() && presence.media.is_some() && h.media != presence.media
            }),
            paused: state.is_none_or(|s| s.paused),
            paused_by: state.and_then(|s| s.paused_by),
            playing: state
                .zip(host_now)
                .is_some_and(|(s, now)| s.playing_at(now)),
            position: state
                .zip(host_now)
                .map_or(player.position, |(s, now)| s.position_at(now)),
            buffered_until: player.cache_time,
            loaded: player.loaded,
            watching: self.core.watching(),
            ready: presence.ready,
            blocked: presence.blocked,
            buffering: presence.buffering,
            waiting_buffer: state.is_some_and(|s| s.waiting_buffer),
            preparing: state
                .and_then(|s| s.transition.as_ref())
                .is_some_and(|t| t.start_at_ms.is_none()),
            scheduled: state
                .and_then(|s| s.transition.as_ref())
                .is_some_and(|t| t.start_at_ms.is_some()),
            starting: state
                .and_then(|s| s.transition.as_ref())
                .is_some_and(|t| t.resume),
            peer_left: self.core.peer_left(),
            scheduled_start_ms: state
                .and_then(|s| s.transition.as_ref())
                .and_then(|t| t.start_at_ms)
                .and(self.core.scheduled_start_ms()),
            drift_ms: state
                .zip(host_now)
                .filter(|_| matched)
                .map(|(s, now)| (player.position_at(self.now) - s.position_at(now)) * 1000.0),
            generation: self.core.generation(),
        }
    }

    fn link_event(&mut self, event: Event) {
        match event {
            Event::Connected { peer } => {
                self.reconnecting = false;
                self.error = None;
                self.peer = Some(peer);
                self.last_heartbeat = f64::NEG_INFINITY;
                self.subtitles.clear();
                self.core.on_connected(self.now);
                self.flush_core();
            }
            Event::Message(message) => {
                if let Message::State(state) = message.as_ref()
                    && state.valid()
                    && let Some((id, Some(streamed))) = &self.stream
                    && state
                        .host
                        .media
                        .as_ref()
                        .is_some_and(|host| host != streamed)
                {
                    let id = *id;
                    self.stop_stream(self.now);
                    self.commands
                        .push(Command::StreamStopped { id, ended: false });
                }
                self.core.receive_message(*message, self.now, self.now);
                self.flush_core();
            }
            Event::Lost => {
                self.disconnected();
                self.reconnecting = true;
                self.commands.push(Command::Close);
                self.commands.push(Command::Connect {
                    at: self.now + RETRY_MS,
                });
            }
            Event::Retry { at } => {
                if self.core.is_connected() {
                    self.disconnected();
                }
                self.commands.push(Command::Close);
                self.commands.push(Command::Connect { at });
            }
            Event::PeerLeft => {
                self.subtitles.clear();
                self.core.on_peer_left(self.now);
                self.flush_core();
                self.commands.push(Command::Pause { paused: true });
                self.commands.push(Command::Close);
                self.notice = Some(match &self.peer {
                    Some(peer) => format!("{peer} encerrou a sala."),
                    None => "O anfitrião encerrou a sala.".into(),
                });
            }
            Event::Fatal(error) => {
                self.disconnected();
                self.reconnecting = false;
                self.error = Some(error.pt_br_web().into());
                self.commands.push(Command::Pause { paused: true });
                self.commands.push(Command::Close);
            }
            Event::Closed => self.disconnected(),
        }
    }

    fn flush_core(&mut self) {
        for output in self.core.take_outputs() {
            match output {
                GuestOutput::Send(message) => self.send_raw(message),
                GuestOutput::Player(cmd) => self.commands.push(match cmd {
                    PlayerCommand::Prepare { token, position } => {
                        Command::Prepare { token, position }
                    }
                    PlayerCommand::Schedule { token, at_ms } => {
                        Command::Schedule { token, at: at_ms }
                    }
                    PlayerCommand::Pause { paused } => Command::Pause { paused },
                    PlayerCommand::Seek { position } => Command::Seek { position },
                    PlayerCommand::Speed { speed } => Command::Speed { speed },
                }),
                GuestOutput::Notice(notice) => {
                    self.notice = Some(match notice {
                        GuestNotice::Reconnected => {
                            "Conexão restabelecida. Aperte reproduzir para continuar.".into()
                        }
                        GuestNotice::StartCancelled => {
                            "Início cancelado. A sessão está pausada; tente reproduzir novamente."
                                .into()
                        }
                    });
                }
                GuestOutput::ClearNotice => self.notice = None,
                GuestOutput::Disconnect => self.link_event(Event::Lost),
                GuestOutput::WebStreamAnswer(answer) => {
                    if self.stream.as_ref().is_some_and(|(id, _)| *id == answer.id) {
                        self.commands.push(Command::StreamAnswer { answer });
                    } else if self.stream.is_none() {
                        self.send_raw(Message::StreamStop {
                            id: answer.id,
                            ended: true,
                        });
                    }
                }
                GuestOutput::StreamStop { id, ended } => {
                    if self
                        .stream
                        .as_ref()
                        .is_some_and(|(current, _)| ended || *current == id)
                    {
                        self.stream = None;
                        self.end_stream();
                        self.commands.push(Command::StreamStopped { id, ended });
                    }
                }
                GuestOutput::SubtitleChunk(chunk) => {
                    if let Some(assembled) = self.subtitles.push(*chunk) {
                        self.commands.push(Command::SubtitleReceived {
                            name: assembled.name,
                            vtt: assembled.vtt,
                            track: assembled.track,
                        });
                    }
                }
                GuestOutput::SubtitleClear => {
                    self.subtitles.clear();
                    self.commands.push(Command::SubtitleCleared);
                }
                GuestOutput::SubtitleFailed { track } => {
                    self.commands.push(Command::SubtitleFailed { track });
                }
            }
        }
    }

    fn send_raw(&mut self, message: Message) {
        if self.core.is_connected() && self.link.send(&message).is_err() {
            self.link_event(Event::Lost);
        }
    }

    fn disconnected(&mut self) {
        self.subtitles.clear();
        self.core.on_disconnected(self.now);
        self.flush_core();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sync2gether_core::{
        frame,
        relay_wire::{MAX_CONTROL, Reply},
        secure::{self, INTRO_PAKE, MAX_FRAME},
    };

    fn first_frame(guest: &mut Guest) -> Vec<u8> {
        let mut reader = frame::Reader::default();
        let output = guest.link.take_output();
        reader.push(&output);
        reader.next(MAX_FRAME).unwrap().unwrap()
    }

    fn paired_guest() -> Guest {
        let code = Code::parse("4821-gato-lua").unwrap();
        let mut guest = Guest::new("4821-gato-lua", "Firefox").unwrap();
        guest.link.open(0.0).unwrap();
        guest.link.take_output();
        guest.link.receive(
            &frame::encode_json(&Reply::Paired, MAX_CONTROL).unwrap(),
            0.0,
        );
        let intro = first_frame(&mut guest);
        let (host, host_message) = secure::pake_start(code.room(), &code.to_string());
        let key = secure::pake_finish(host, &intro[1..]).unwrap();
        let mut answer = vec![INTRO_PAKE];
        answer.extend(host_message);
        guest
            .link
            .receive(&frame::encode(&answer, MAX_FRAME).unwrap(), 1.0);
        let first = first_frame(&mut guest);
        let responded = secure::respond(&key, "desktop", &first).unwrap();
        let events = guest
            .link
            .receive(&frame::encode(&responded.answer, MAX_FRAME).unwrap(), 2.0);
        for event in events {
            guest.link_event(event);
        }
        assert!(guest.is_connected());
        guest
    }

    #[test]
    fn a_retry_while_connected_resets_the_connection_state() {
        let mut guest = paired_guest();
        assert!(guest.is_connected());
        guest.link_event(Event::Retry { at: 900.0 });
        assert!(!guest.is_connected());
        assert!(guest.snapshot().is_none());
        let tail: Vec<&Command> = guest.commands.iter().rev().take(2).collect();
        assert!(
            matches!(
                tail.as_slice(),
                [Command::Connect { at }, Command::Close] if (*at - 900.0).abs() < 0.001
            ),
            "{:?}",
            guest.commands
        );
    }

    #[test]
    fn a_new_stream_offer_replaces_the_previous_one() {
        let mut guest = paired_guest();
        let streaming = Snapshot {
            revision: 1,
            position: 1.0,
            paused: false,
            paused_by: None,
            waiting_buffer: false,
            host_ms: 0.0,
            transition: None,
            host: Presence {
                media: Some(Media {
                    hash: "a".repeat(64),
                    bytes: 4096,
                }),
                ready: true,
                web_stream: true,
                ..Presence::default()
            },
            guest: Presence::default(),
        };
        guest
            .core
            .receive_message(Message::State(Box::new(streaming)), 0.0, 0.0);
        guest.flush_core();
        let sdp = "v=0\r\na=fingerprint:sha-256 AA:BB\r\n".to_owned();
        assert!(guest.stream_offer(1, sdp.clone(), 0.0));
        assert_eq!(guest.stream, Some((1, None)));
        assert!(guest.stream_offer(2, sdp, 0.0));
        assert_eq!(guest.stream, Some((2, None)));
    }
}
