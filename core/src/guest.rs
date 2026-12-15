use crate::{
    driver::{
        BufferHint, BufferLatch, LATE_START_MS, MAX_SCHEDULE_LEAD_MS, MIN_SCHEDULE_LEAD_MS,
        PlayerCommand, PlayerDriver, PlayerStatus, START_GRACE_MS, STATUS_FRESH_MS,
        WatchingTracker,
    },
    protocol::{
        Control, Media, Message, Playback, Presence, Snapshot, SubtitleChunk, WebStreamAnswer,
    },
    sync::Clock,
};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuestNotice {
    Reconnected,
    StartCancelled,
}

#[derive(Clone, Debug)]
pub enum GuestOutput {
    Send(Message),
    Player(PlayerCommand),
    Notice(GuestNotice),
    ClearNotice,
    Disconnect,
    WebStreamAnswer(Box<WebStreamAnswer>),
    StreamStop { id: u64, ended: bool },
    SubtitleChunk(Box<SubtitleChunk>),
    SubtitleClear,
    SubtitleFailed { track: u8 },
}

pub struct GuestCore {
    clock: Clock,
    pings: VecDeque<f64>,
    presence: Presence,
    snapshot: Option<Snapshot>,
    player: PlayerStatus,
    driver: PlayerDriver,
    watching: WatchingTracker,
    buffer: BufferLatch,
    buffer_hint: BufferHint,
    generation: u64,
    connected: bool,
    fatal_error: bool,
    player_failed: bool,
    peer_left: bool,
    outputs: Vec<GuestOutput>,
}

impl GuestCore {
    pub fn new(web_guest: bool) -> Self {
        Self {
            clock: Clock::default(),
            pings: VecDeque::new(),
            presence: Presence {
                web_guest,
                webrtc_stream: true,
                ..Presence::default()
            },
            snapshot: None,
            player: PlayerStatus::default(),
            driver: PlayerDriver::default(),
            watching: WatchingTracker::default(),
            buffer: BufferLatch::Idle,
            buffer_hint: BufferHint {
                web_mode: web_guest,
                ..BufferHint::default()
            },
            generation: 0,
            connected: false,
            fatal_error: false,
            player_failed: false,
            peer_left: false,
            outputs: Vec::new(),
        }
    }

    pub fn take_outputs(&mut self) -> Vec<GuestOutput> {
        std::mem::take(&mut self.outputs)
    }

    pub fn clock(&self) -> &Clock {
        &self.clock
    }

    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.snapshot.as_ref()
    }

    pub fn presence(&self) -> &Presence {
        &self.presence
    }

    pub fn presence_mut(&mut self) -> &mut Presence {
        &mut self.presence
    }

    pub fn host_outdated(&self) -> bool {
        !self.presence.web_guest
            && self
                .snapshot
                .as_ref()
                .is_some_and(|state| !state.host.can_negotiate_stream())
    }

    pub fn player(&self) -> &PlayerStatus {
        &self.player
    }

    pub fn set_player(&mut self, status: PlayerStatus) {
        self.player = status;
    }

    pub fn is_player_failed(&self) -> bool {
        self.player_failed
    }

    pub fn is_connected(&self) -> bool {
        self.connected
    }

    pub fn watching(&self) -> bool {
        self.watching.watching
    }

    pub fn watching_media(&self) -> Option<&Media> {
        self.watching.media.as_ref()
    }

    pub fn set_watching(&mut self, watching: bool, media: Option<Media>) {
        self.watching.watching = watching;
        self.watching.media = media;
    }

    pub fn peer_left(&self) -> bool {
        self.peer_left
    }

    pub fn set_peer_left(&mut self, left: bool) {
        self.peer_left = left;
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn set_generation(&mut self, generation: u64) {
        if generation != self.generation {
            self.player_failed = false;
        }
        self.generation = generation;
    }

    pub fn set_fatal_error(&mut self, fatal: bool) {
        self.fatal_error = fatal;
    }

    pub fn set_buffer_hint(&mut self, mut hint: BufferHint) {
        hint.web_mode = self.presence.web_guest;
        self.buffer_hint = hint;
    }

    pub fn reset_buffer_latch(&mut self) {
        self.buffer = BufferLatch::Idle;
    }

    pub fn scheduled_start_ms(&self) -> Option<f64> {
        self.driver.scheduled_start_ms
    }

    pub fn last_start_ms(&self) -> Option<f64> {
        self.driver.last_start_ms
    }

    pub fn last_start_id(&self) -> Option<u64> {
        self.driver.last_start_id
    }

    pub fn reset_player(&mut self) {
        self.player = PlayerStatus::default();
    }

    pub fn reset_operation(&mut self, now: f64) {
        let outputs = &mut self.outputs;
        self.driver
            .reset_operation(now, &mut |cmd| outputs.push(GuestOutput::Player(cmd)));
    }

    pub fn on_connected(&mut self, now: f64) {
        if self.watching.watching {
            self.outputs
                .push(GuestOutput::Notice(GuestNotice::Reconnected));
        }
        self.on_disconnected(now);
        self.connected = true;
        self.peer_left = false;
        self.refresh_presence(now);
        self.send(Message::Presence(Box::new(self.presence.clone())));
    }

    pub fn on_disconnected(&mut self, now: f64) {
        self.connected = false;
        self.clock = Clock::default();
        self.snapshot = None;
        self.pings.clear();
        let outputs = &mut self.outputs;
        self.driver
            .on_disconnected(now, &mut |cmd| outputs.push(GuestOutput::Player(cmd)));
    }

    pub fn on_peer_left(&mut self, now: f64) {
        self.on_disconnected(now);
        self.peer_left = true;
    }

    pub fn control(&mut self, control: Control, now: f64) {
        if !control.valid() {
            return;
        }
        self.outputs.push(GuestOutput::ClearNotice);
        if matches!(control, Control::Play) {
            self.buffer.clear_on_play(self.player.buffering);
        }
        if self.connected {
            if matches!(control, Control::Play) {
                self.refresh_presence(now);
                self.send(Message::Presence(Box::new(self.presence.clone())));
            }
            self.send(Message::Request(control));
        }
    }

    pub fn heartbeat(&mut self, now: f64) {
        if !self.connected {
            return;
        }
        self.refresh_presence(now);
        self.send(Message::Presence(Box::new(self.presence.clone())));
        self.pings.push_back(now);
        while self.pings.len() > 16 {
            self.pings.pop_front();
        }
        self.send(Message::Ping { sent_ms: now });
    }

    pub fn receive_message(&mut self, message: Message, received_ms: f64, now: f64) {
        match message {
            Message::State(state) if state.valid() => {
                let accept = self.snapshot.as_ref().is_none_or(|old| {
                    state.revision > old.revision
                        || (state.revision == old.revision && state.host_ms >= old.host_ms)
                });
                if accept {
                    if self
                        .snapshot
                        .as_ref()
                        .is_some_and(|old| state.host_ms + 5000.0 < old.host_ms)
                    {
                        self.clock = Clock::default();
                    }
                    self.apply_snapshot(*state, now);
                }
            }
            Message::Pong {
                sent_ms,
                received_ms: t2,
                sent_host_ms: t3,
            } => {
                if let Some(index) = self
                    .pings
                    .iter()
                    .position(|sent| (*sent - sent_ms).abs() < 0.001)
                {
                    self.pings.remove(index);
                    self.clock.sample(sent_ms, t2, t3, received_ms);
                    self.refresh_presence(now);
                }
            }
            Message::StreamOffer(offer) if offer.valid() => {
                self.send(Message::StreamStop {
                    id: offer.id,
                    ended: false,
                });
            }
            Message::WebStreamAnswer(answer) if answer.valid() => {
                self.outputs.push(GuestOutput::WebStreamAnswer(answer));
            }
            Message::StreamStop { id, ended } => {
                self.outputs.push(GuestOutput::StreamStop { id, ended });
            }
            Message::SubtitleChunk(chunk) if chunk.valid() => {
                self.outputs.push(GuestOutput::SubtitleChunk(chunk));
            }
            Message::SubtitleClear => {
                self.outputs.push(GuestOutput::SubtitleClear);
            }
            Message::SubtitleFailed { track } => {
                self.outputs.push(GuestOutput::SubtitleFailed { track });
            }
            _ => {
                if !self.presence.web_guest {
                    self.on_disconnected(now);
                    self.outputs.push(GuestOutput::Disconnect);
                }
            }
        }
    }

    pub fn player_status(&mut self, status: PlayerStatus, now: f64) {
        if status.generation != self.generation {
            self.progress(now);
            return;
        }
        if status.loaded && !status.blocked && !status.ended {
            self.player_failed = false;
        }
        self.player = status;
        self.refresh_presence(now);
        if self.presence.blocked
            && !self.presence.web_guest
            && let Some(id) = self.driver.starting
        {
            self.operation_failed(id, now);
        }
        self.progress(now);
    }

    pub fn player_prepared(&mut self, token: u64, now: f64) {
        if let Some(wire) = self.driver.player_prepared(token) {
            self.send(Message::Prepared { id: wire });
        }
        self.progress(now);
    }

    pub fn player_started(&mut self, token: u64, at_ms: f64, now: f64) {
        self.driver.player_started(token, at_ms, &self.clock, now);
        self.progress(now);
    }

    pub fn player_missed(&mut self, token: u64, now: f64) {
        if let Some(wire) = self.driver.player_missed(token) {
            self.operation_failed(wire, now);
        }
        self.progress(now);
    }

    pub fn player_error(&mut self, now: f64) {
        self.player_failed = true;
        self.control(Control::Pause, now);
        self.progress(now);
    }

    pub fn player_unavailable(&mut self, now: f64) {
        self.fatal_error = true;
        self.control(Control::Pause, now);
        self.progress(now);
    }

    pub fn refresh_presence(&mut self, now: f64) {
        let p = &self.player;
        let buffering = self.buffer.update(p, self.buffer_hint, now);
        let presence = &mut self.presence;
        presence.buffering = buffering;
        presence.ready = p.loaded
            && p.generation == self.generation
            && presence.media.is_some()
            && !self.fatal_error
            && !self.player_failed
            && now - p.measured_ms < STATUS_FRESH_MS;
        presence.blocked = p.blocked || buffering || self.fatal_error || self.player_failed;
        presence.ended = p.ended;
        presence.duration = if p.duration.is_finite() {
            p.duration.max(0.0)
        } else {
            0.0
        };
        presence.clock_ready = self.clock.ready(now);
        presence.rtt_ms = self.clock.rtt_ms.clamp(0.0, 3000.0);
        presence.uncertainty_ms = self.clock.uncertainty_ms.clamp(0.0, 3000.0);
        presence.playback = self.clock.host_now(p.measured_ms).map(|host_ms| Playback {
            position: p.position.max(0.0),
            host_ms,
            speed: p.speed.clamp(0.5, 2.0),
            paused: p.paused || presence.blocked,
            seeking: p.seeking,
        });
    }

    fn apply_snapshot(&mut self, state: Snapshot, now: f64) {
        self.watching.update(self.snapshot.as_ref(), &state);
        self.snapshot = Some(state.clone());
        if let Some(t) = &state.transition {
            if self.driver.failed == Some(t.id) {
                return;
            }
            let began = {
                let outputs = &mut self.outputs;
                self.driver
                    .begin_prepare(t.id, t.position, now, &mut |cmd| {
                        outputs.push(GuestOutput::Player(cmd))
                    })
            };
            if began {
                self.outputs.push(GuestOutput::ClearNotice);
            }
            if let Some(start) = t.start_at_ms {
                if self.driver.prepared != Some(t.id) {
                    let early = self.presence.web_guest
                        && self
                            .clock
                            .host_now(now)
                            .is_some_and(|host_now| start > host_now + MIN_SCHEDULE_LEAD_MS);
                    if !early {
                        self.operation_failed(t.id, now);
                    }
                    return;
                }
                if self.driver.scheduled != Some(t.id) {
                    let Some(host_now) = self.clock.host_now(now) else {
                        if !self.presence.web_guest {
                            self.operation_failed(t.id, now);
                        }
                        return;
                    };
                    let lead = start - host_now;
                    let usable = if self.presence.web_guest {
                        (-LATE_START_MS..=MAX_SCHEDULE_LEAD_MS).contains(&lead)
                    } else {
                        (MIN_SCHEDULE_LEAD_MS..=MAX_SCHEDULE_LEAD_MS).contains(&lead)
                    };
                    if !usable {
                        self.operation_failed(t.id, now);
                        return;
                    }
                    let at_ms = now + lead.max(0.0);
                    let outputs = &mut self.outputs;
                    self.driver.arm_schedule(t.id, start, at_ms, &mut |cmd| {
                        outputs.push(GuestOutput::Player(cmd))
                    });
                    self.send(Message::Armed { id: t.id });
                }
            }
        } else if state.paused {
            let outputs = &mut self.outputs;
            self.driver.on_paused(state.revision, now, &mut |cmd| {
                outputs.push(GuestOutput::Player(cmd))
            });
        } else {
            self.driver.clear_operation();
        }
    }

    pub fn progress(&mut self, now: f64) {
        self.refresh_presence(now);
        let Some(id) = self.driver.starting else {
            return;
        };
        if self.presence.web_guest {
            let late = self
                .driver
                .start_deadline_ms
                .is_some_and(|at| now > at + START_GRACE_MS);
            if self.player.blocked || !self.player.loaded || late {
                self.operation_failed(id, now);
            }
        } else if !self.clock.ready(now) || !self.presence.ready || self.presence.blocked {
            self.operation_failed(id, now);
        }
    }

    pub fn correct(&mut self, now: f64) {
        let outputs = &mut self.outputs;
        self.driver.correct(
            self.snapshot.as_ref(),
            &self.player,
            self.presence.ready,
            &self.clock,
            now,
            &mut |cmd| outputs.push(GuestOutput::Player(cmd)),
        );
    }

    fn operation_failed(&mut self, id: u64, now: f64) {
        let failed = {
            let outputs = &mut self.outputs;
            self.driver
                .fail_operation(id, now, &mut |cmd| outputs.push(GuestOutput::Player(cmd)))
        };
        if failed {
            self.outputs
                .push(GuestOutput::Notice(GuestNotice::StartCancelled));
            self.send(Message::Failed { id });
        }
    }

    fn send(&mut self, message: Message) {
        if self.connected {
            self.outputs.push(GuestOutput::Send(message));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        driver::BUFFER_MAX_RECOVERY_MS,
        protocol::{Media, Transition},
    };

    fn loaded_guest(web: bool) -> GuestCore {
        let mut guest = GuestCore::new(web);
        guest.on_connected(0.0);
        let _ = guest.take_outputs();
        guest.set_generation(1);
        guest.presence_mut().media = Some(Media {
            hash: "a".repeat(64),
            bytes: 4096,
        });
        guest.set_player(PlayerStatus {
            generation: 1,
            duration: 60.0,
            loaded: true,
            ..Default::default()
        });
        guest.refresh_presence(0.0);
        guest
    }

    fn healthy_status(now: f64) -> PlayerStatus {
        PlayerStatus {
            generation: 1,
            measured_ms: now,
            duration: 60.0,
            loaded: true,
            ..Default::default()
        }
    }

    fn state(revision: u64, host_ms: f64) -> Snapshot {
        Snapshot {
            revision,
            position: 1.0,
            paused: true,
            paused_by: None,
            waiting_buffer: false,
            host_ms,
            transition: None,
            host: Presence {
                media: Some(Media {
                    hash: "a".repeat(64),
                    bytes: 4096,
                }),
                file_name: Some("Filme.mp4".into()),
                ready: true,
                duration: 60.0,
                ..Presence::default()
            },
            guest: Presence {
                media: Some(Media {
                    hash: "a".repeat(64),
                    bytes: 4096,
                }),
                web_guest: true,
                ..Presence::default()
            },
        }
    }

    fn resume_start(id: u64, start_ms: f64) -> Snapshot {
        let mut s = state(9, 0.0);
        s.paused = false;
        s.transition = Some(Transition {
            id,
            position: 1.0,
            resume: true,
            start_at_ms: Some(start_ms),
        });
        s
    }

    #[test]
    fn an_older_host_is_detected_and_its_stream_offer_is_refused_at_once() {
        let mut desktop = GuestCore::new(false);
        assert!(desktop.presence().can_negotiate_stream());
        assert!(!desktop.host_outdated());
        desktop.on_connected(0.0);
        let offer = format!(
            r#"{{"StreamOffer":{{"id":7,"media":{{"hash":"{hash}","bytes":4096}},"file_name":"Filme.mkv","duration":60.0,"chunk_size":262144,"hash_table_digest":"{hash}","cert_fingerprint":"{hash}","candidates":["192.168.0.2:5000"]}}}}"#,
            hash = "a".repeat(64)
        );
        desktop.receive_message(serde_json::from_str(&offer).unwrap(), 10.0, 10.0);
        assert!(desktop.take_outputs().iter().any(|output| matches!(
            output,
            GuestOutput::Send(Message::StreamStop {
                id: 7,
                ended: false
            })
        )));

        let mut from_host = state(1, 20.0);
        desktop.receive_message(Message::State(Box::new(from_host.clone())), 20.0, 20.0);
        assert!(desktop.host_outdated());

        from_host.revision = 2;
        from_host.host_ms = 30.0;
        from_host.host.webrtc_stream = true;
        desktop.receive_message(Message::State(Box::new(from_host)), 30.0, 30.0);
        assert!(!desktop.host_outdated());

        let mut browser = GuestCore::new(true);
        browser.receive_message(Message::State(Box::new(state(1, 20.0))), 20.0, 20.0);
        assert!(!browser.host_outdated());
    }

    #[test]
    fn a_player_error_keeps_the_guest_blocked_until_the_player_is_healthy() {
        let mut guest = loaded_guest(true);
        assert!(guest.presence().ready);
        assert!(!guest.presence().blocked);

        guest.player_error(10.0);
        assert!(!guest.presence().ready);
        assert!(guest.presence().blocked);

        guest.refresh_presence(10.0);
        assert!(!guest.presence().ready);
        assert!(guest.presence().blocked);

        guest.player_status(healthy_status(20.0), 20.0);
        assert!(guest.presence().ready);
        assert!(!guest.presence().blocked);
    }

    #[test]
    fn new_generation_clears_the_player_error() {
        let mut guest = loaded_guest(true);
        guest.player_error(10.0);
        assert!(guest.is_player_failed());
        guest.set_generation(2);
        assert!(!guest.is_player_failed());
    }

    #[test]
    fn buffering_stays_latched_until_there_is_audio_ahead() {
        let mut guest = loaded_guest(true);
        let mut stalled = healthy_status(10.0);
        stalled.buffering = true;
        stalled.position = 10.0;
        stalled.cache_time = 10.0;
        guest.player_status(stalled.clone(), 10.0);
        assert!(guest.presence().buffering);

        let mut blip = stalled;
        blip.buffering = false;
        blip.measured_ms = 11.0;
        guest.player_status(blip.clone(), 11.0);
        assert!(guest.presence().buffering);

        let mut recovered = blip;
        recovered.measured_ms = 20.0;
        recovered.cache_time = 13.0;
        guest.player_status(recovered, 20.0);
        assert!(!guest.presence().buffering);
    }

    #[test]
    fn a_latch_that_never_fills_up_gives_up_after_twelve_seconds() {
        let mut guest = loaded_guest(true);
        let mut stalled = healthy_status(10.0);
        stalled.buffering = true;
        stalled.position = 10.0;
        stalled.cache_time = 10.0;
        guest.player_status(stalled.clone(), 10.0);
        stalled.buffering = false;
        stalled.measured_ms = 11.0;
        guest.player_status(stalled.clone(), 11.0);
        assert!(guest.presence().buffering);
        stalled.measured_ms = 11.0 + BUFFER_MAX_RECOVERY_MS;
        guest.player_status(stalled, 11.0 + BUFFER_MAX_RECOVERY_MS);
        assert!(!guest.presence().buffering);
    }

    #[test]
    fn a_scheduled_start_survives_a_buffer_blip_but_not_a_broken_player() {
        let mut guest = loaded_guest(true);
        guest.driver.requested = Some(9);
        guest.driver.scheduled = Some(9);
        guest.driver.starting = Some(9);
        guest.driver.start_deadline_ms = Some(20_000.0);

        let mut buffering = healthy_status(10.0);
        buffering.buffering = true;
        buffering.cache_time = 10.0;
        guest.player_status(buffering, 10.0);
        assert_eq!(guest.driver.starting, Some(9));
        assert!(guest.driver.failed.is_none());

        let mut broken = healthy_status(11.0);
        broken.blocked = true;
        guest.player_status(broken, 11.0);
        assert_eq!(guest.driver.failed, Some(9));
    }

    #[test]
    fn a_scheduled_start_is_given_up_after_the_grace_period() {
        let mut guest = loaded_guest(true);
        guest.driver.requested = Some(4);
        guest.driver.scheduled = Some(4);
        guest.driver.starting = Some(4);
        guest.driver.start_deadline_ms = Some(1_000.0);
        guest.progress(1_000.0 + START_GRACE_MS - 1.0);
        assert_eq!(guest.driver.starting, Some(4));
        guest.progress(1_000.0 + START_GRACE_MS + 1.0);
        assert_eq!(guest.driver.failed, Some(4));
    }

    #[test]
    fn a_countdown_that_arrives_before_preparing_is_given_a_chance() {
        let mut guest = loaded_guest(true);
        guest.clock = Clock::host();
        guest.receive_message(Message::State(Box::new(resume_start(4, 9_000.0))), 0.0, 0.0);
        assert_eq!(guest.driver.requested, Some(4));
        assert!(guest.driver.failed.is_none());
        let outs = guest.take_outputs();
        let token = outs
            .iter()
            .find_map(|o| match o {
                GuestOutput::Player(PlayerCommand::Prepare { token, .. }) => Some(*token),
                _ => None,
            })
            .expect("Prepare esperado");

        guest.player_prepared(token, 10.0);
        assert_eq!(guest.driver.prepared, Some(4));
        let _ = guest.take_outputs();
        guest.receive_message(
            Message::State(Box::new(resume_start(4, 9_000.0))),
            10.0,
            10.0,
        );
        assert_eq!(guest.driver.scheduled, Some(4));
        let outs = guest.take_outputs();
        assert!(outs.iter().any(|o| matches!(
            o,
            GuestOutput::Player(PlayerCommand::Schedule { at_ms, .. }) if (*at_ms - 9_000.0).abs() < 1.0
        )));
    }

    #[test]
    fn a_start_already_in_the_past_is_cancelled() {
        let mut guest = loaded_guest(true);
        guest.clock = Clock::host();
        guest.driver.requested = Some(4);
        guest.driver.prepared = Some(4);
        guest.receive_message(
            Message::State(Box::new(resume_start(4, 500.0))),
            10_000.0,
            10_000.0,
        );
        assert_eq!(guest.driver.failed, Some(4));
        assert_eq!(guest.driver.scheduled, None);
    }

    #[test]
    fn a_restarted_host_clock_is_accepted_with_a_newer_revision() {
        let mut guest = loaded_guest(true);
        guest.clock = Clock::host();
        guest.receive_message(Message::State(Box::new(state(5, 1_000_000.0))), 0.0, 0.0);
        assert_eq!(guest.snapshot().unwrap().revision, 5);
        guest.receive_message(Message::State(Box::new(state(6, 1_000.0))), 0.0, 0.0);
        assert_eq!(guest.snapshot().unwrap().revision, 6);
        assert_eq!(guest.snapshot().unwrap().host_ms, 1_000.0);
        assert!(!guest.clock().ready(0.0));
        guest.receive_message(Message::State(Box::new(state(6, 500.0))), 0.0, 0.0);
        assert_eq!(guest.snapshot().unwrap().host_ms, 1_000.0);
    }
}
