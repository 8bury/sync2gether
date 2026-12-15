pub use crate::driver::{
    BUFFER_MIN_CLEAR_MS, BUFFER_RESUME_SECS, CORRECT_FRESH_MS, MIN_SCHEDULE_LEAD_MS, PlayerCommand,
    PlayerStatus, STATUS_FRESH_MS,
};
use crate::{
    driver::{BufferHint, BufferLatch, PlayerDriver, WatchingTracker},
    protocol::{Control, Media, Message, Playback, Presence, Side, Snapshot, WebStreamOffer},
    session::Session,
    sync::Clock,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingApproval {
    pub id: u64,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalDecision {
    pub id: u64,
    pub name: String,
    pub accepted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HostNotice {
    Reconnected,
    StartCancelled,
    StartTimeout,
}

#[derive(Clone, Debug)]
pub enum HostOutput {
    Send(Message),
    Player(PlayerCommand),
    Notice(HostNotice),
    ClearNotice,
    Disconnect,
    WebGuestJoined,
    WebStreamOffer(Box<WebStreamOffer>),
    StreamStop { id: u64, ended: bool },
    SubtitleRequest { track: u8 },
}

pub struct Host {
    session: Session,
    clock: Clock,
    driver: PlayerDriver,
    snapshot: Option<Snapshot>,
    presence: Presence,
    player: PlayerStatus,
    generation: u64,
    recover: bool,
    watching: WatchingTracker,
    buffer_latch: BufferLatch,
    fatal_error: bool,
    player_failed: bool,
    stream_errored: bool,
    peer_left: bool,
    guest_announced: bool,
    pending_approval: Option<PendingApproval>,
    outputs: Vec<HostOutput>,
}

impl Default for Host {
    fn default() -> Self {
        Self::new(0.0, 0.0)
    }
}

impl Host {
    pub fn new(position: f64, now: f64) -> Self {
        let mut session = Session::default();
        session.state.position = position;
        session.state.host_ms = now;
        Self {
            session,
            clock: Clock::host(),
            driver: PlayerDriver::default(),
            snapshot: None,
            presence: Presence {
                webrtc_stream: true,
                ..Presence::default()
            },
            player: PlayerStatus::default(),
            generation: 0,
            recover: false,
            watching: WatchingTracker::default(),
            buffer_latch: BufferLatch::Idle,
            fatal_error: false,
            player_failed: false,
            stream_errored: false,
            peer_left: false,
            guest_announced: false,
            pending_approval: None,
            outputs: Vec::new(),
        }
    }

    pub fn take_outputs(&mut self) -> Vec<HostOutput> {
        std::mem::take(&mut self.outputs)
    }

    pub fn session(&self) -> &Session {
        &self.session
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

    pub fn clock(&self) -> &Clock {
        &self.clock
    }

    pub fn is_connected(&self) -> bool {
        self.session.connected
    }

    pub fn guest_outdated(&self) -> bool {
        self.guest_announced && !self.session.state.guest.can_negotiate_stream()
    }

    pub fn guest_is_web(&self) -> bool {
        self.session.state.guest.web_guest
    }

    pub fn can_send(&self, message: &Message) -> bool {
        if !self.session.connected {
            return false;
        }
        if matches!(
            message,
            Message::SubtitleChunk(_) | Message::SubtitleClear | Message::SubtitleFailed { .. }
        ) {
            return self.session.state.guest.web_guest;
        }
        true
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

    pub fn scheduled_start_ms(&self) -> Option<f64> {
        self.driver.scheduled_start_ms
    }

    pub fn last_start_ms(&self) -> Option<f64> {
        self.driver.last_start_ms
    }

    pub fn last_start_id(&self) -> Option<u64> {
        self.driver.last_start_id
    }

    pub fn pending_approval(&self) -> Option<&PendingApproval> {
        self.pending_approval.as_ref()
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

    pub fn set_stream_errored(&mut self, errored: bool) {
        self.stream_errored = errored;
    }

    pub fn reset_buffer_latch(&mut self) {
        self.buffer_latch = BufferLatch::Idle;
    }

    pub fn begin_loading(&mut self, generation: u64, now: f64) {
        self.generation = generation;
        self.player_failed = false;
        self.watching.reset();
        self.buffer_latch = BufferLatch::Idle;
        self.control(Control::Pause, Side::Host, now);
        self.reset_operation(now);
        self.presence.ready = false;
        self.presence.media = None;
        self.presence.file_name = None;
        self.presence.loading = true;
        self.presence.verification = None;
    }

    pub fn set_media_loaded(&mut self, media: Media, now: f64) {
        self.session.apply(Control::Pause, now);
        self.session.state.position = 0.0;
        self.session.state.host_ms = now;
        self.reset_operation(now);
        self.player_failed = false;
        self.presence.media = Some(media);
        self.presence.ready = false;
        self.presence.streaming = false;
        self.presence.loading = false;
        self.presence.verification = None;
        self.player = PlayerStatus::default();
    }

    pub fn request_approval(&mut self, id: u64, name: String) {
        self.pending_approval = Some(PendingApproval { id, name });
    }

    pub fn approval_finished(&mut self, id: u64) -> bool {
        if self.pending_approval.as_ref().is_some_and(|p| p.id == id) {
            self.pending_approval = None;
            true
        } else {
            false
        }
    }

    pub fn approve(&mut self, id: u64, accept: bool) -> Option<ApprovalDecision> {
        if self.pending_approval.as_ref().is_some_and(|p| p.id == id)
            && let Some(pending) = self.pending_approval.take()
        {
            if accept {
                self.watching.reset();
            }
            Some(ApprovalDecision {
                id: pending.id,
                name: pending.name,
                accepted: accept,
            })
        } else {
            None
        }
    }

    pub fn on_connected(&mut self, now: f64) {
        if self.watching.watching {
            self.outputs
                .push(HostOutput::Notice(HostNotice::Reconnected));
        }
        self.on_disconnected(now);
        self.session.connected = true;
        self.peer_left = false;
        self.recover = true;
        self.clock = Clock::host();
        self.publish(now);
    }

    pub fn on_disconnected(&mut self, now: f64) {
        self.snapshot = None;
        self.guest_announced = false;
        self.session.disconnect(now);
        let outputs = &mut self.outputs;
        self.driver
            .on_disconnected(now, &mut |cmd| outputs.push(HostOutput::Player(cmd)));
    }

    pub fn on_peer_left(&mut self, now: f64) {
        self.on_disconnected(now);
        self.peer_left = true;
    }

    pub fn receive_message(&mut self, message: Message, received_ms: f64, now: f64) {
        match message {
            Message::Presence(p) if p.valid() => {
                let became_web_guest = !self.session.state.guest.web_guest && p.web_guest;
                self.session.state.guest = *p;
                self.guest_announced = true;
                if became_web_guest {
                    self.outputs.push(HostOutput::WebGuestJoined);
                }
                self.progress(now);
            }
            Message::Request(control) => {
                self.control(control, Side::Guest, now);
            }
            Message::Prepared { id } => {
                self.refresh_presence(now);
                self.session.prepared(id, true, now);
                self.publish(now);
            }
            Message::Armed { id } => {
                self.session.armed(id, now);
                self.publish(now);
            }
            Message::Failed { id } => {
                self.session.fail(id, now);
                self.publish(now);
            }
            Message::Ping { sent_ms } if sent_ms.is_finite() => {
                self.send(Message::Pong {
                    sent_ms,
                    received_ms,
                    sent_host_ms: now,
                });
            }
            Message::StreamRequest => {}
            Message::WebStreamOffer(offer) if offer.valid() => {
                self.outputs.push(HostOutput::WebStreamOffer(offer));
            }
            Message::SubtitleRequest { track } => {
                if self.session.connected && self.session.state.guest.web_guest {
                    self.outputs.push(HostOutput::SubtitleRequest { track });
                }
            }
            Message::StreamStop { id, ended } => {
                self.outputs.push(HostOutput::StreamStop { id, ended });
            }
            _ => {
                self.on_disconnected(now);
                self.outputs.push(HostOutput::Disconnect);
            }
        }
    }

    pub fn control(&mut self, control: Control, by: Side, now: f64) {
        if !control.valid() {
            return;
        }
        self.outputs.push(HostOutput::ClearNotice);
        if matches!(control, Control::Play) {
            self.buffer_latch.clear_on_play(self.player.buffering);
        }
        self.refresh_presence(now);
        if self.session.request(control, by, now) {
            if matches!(control, Control::Play) {
                self.watching.watching = true;
                self.watching.media = self.presence.media.clone();
            }
            self.publish(now);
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
            && let Some(id) = self.driver.starting
        {
            self.operation_failed(id, now);
        }
        self.progress(now);
    }

    pub fn player_prepared(&mut self, token: u64, now: f64) {
        if let Some(id) = self.driver.player_prepared(token) {
            self.session.prepared(id, false, now);
            self.publish(now);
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
        self.control(Control::Pause, Side::Host, now);
        self.progress(now);
    }

    pub fn player_unavailable(&mut self, now: f64) {
        self.fatal_error = true;
        self.control(Control::Pause, Side::Host, now);
        self.progress(now);
    }

    pub fn heartbeat(&mut self, now: f64) {
        self.refresh_presence(now);
        self.publish(now);
    }

    pub fn refresh_presence(&mut self, now: f64) {
        let p = &self.player;
        let hint = BufferHint {
            stream_errored: self.stream_errored,
            ..BufferHint::default()
        };
        self.presence.buffering = self.buffer_latch.update(p, hint, now);
        self.presence.ready = p.loaded
            && p.generation == self.generation
            && self.presence.media.is_some()
            && !self.fatal_error
            && !self.player_failed
            && now - p.measured_ms < STATUS_FRESH_MS;
        self.presence.blocked =
            p.blocked || self.presence.buffering || self.fatal_error || self.player_failed;
        self.presence.ended = p.ended;
        self.presence.duration = if p.duration.is_finite() {
            p.duration.max(0.0)
        } else {
            0.0
        };
        self.presence.clock_ready = self.clock.ready(now);
        self.presence.rtt_ms = self.clock.rtt_ms;
        self.presence.uncertainty_ms = self.clock.uncertainty_ms;
        self.presence.stream_progress = None;
        self.presence.playback = self.clock.host_now(p.measured_ms).map(|host_ms| Playback {
            position: p.position.max(0.0),
            host_ms,
            speed: p.speed.clamp(0.5, 2.0),
            paused: p.paused || self.presence.blocked,
            seeking: p.seeking,
        });
        self.session.state.host = self.presence.clone();
    }

    pub fn publish(&mut self, now: f64) {
        self.refresh_presence(now);
        let state = self.session.snapshot(now);
        self.send(Message::State(Box::new(state.clone())));
        self.apply_snapshot(state, now);
    }

    pub fn apply_snapshot(&mut self, state: Snapshot, now: f64) {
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
                        outputs.push(HostOutput::Player(cmd))
                    })
            };
            if began {
                self.outputs.push(HostOutput::ClearNotice);
            }
            if let Some(start) = t.start_at_ms {
                if self.driver.prepared != Some(t.id) {
                    self.operation_failed(t.id, now);
                    return;
                }
                if self.driver.scheduled != Some(t.id) && self.session.host_can_arm() {
                    let Some(host_now) = self.clock.host_now(now) else {
                        self.operation_failed(t.id, now);
                        return;
                    };
                    if start - host_now < MIN_SCHEDULE_LEAD_MS {
                        self.operation_failed(t.id, now);
                        return;
                    }
                    let outputs = &mut self.outputs;
                    self.driver
                        .arm_schedule(t.id, start, now + (start - host_now), &mut |cmd| {
                            outputs.push(HostOutput::Player(cmd))
                        });
                }
            }
        } else if state.paused {
            let outputs = &mut self.outputs;
            self.driver.on_paused(state.revision, now, &mut |cmd| {
                outputs.push(HostOutput::Player(cmd))
            });
        } else {
            self.driver.clear_operation();
        }
    }

    pub fn progress(&mut self, now: f64) {
        self.refresh_presence(now);
        let before = self.session.state.revision;
        if self.recover && self.session.ready() {
            self.recover = false;
            self.session
                .apply(Control::Seek(self.session.position(now)), now);
        }
        if self.session.advance(now) {
            self.outputs
                .push(HostOutput::Notice(HostNotice::StartTimeout));
        }
        if self.session.state.revision != before {
            self.publish(now);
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
            &mut |cmd| outputs.push(HostOutput::Player(cmd)),
        );
    }

    pub fn reset_operation(&mut self, now: f64) {
        let outputs = &mut self.outputs;
        self.driver
            .reset_operation(now, &mut |cmd| outputs.push(HostOutput::Player(cmd)));
    }

    fn operation_failed(&mut self, id: u64, now: f64) {
        let failed = {
            let outputs = &mut self.outputs;
            self.driver
                .fail_operation(id, now, &mut |cmd| outputs.push(HostOutput::Player(cmd)))
        };
        if failed {
            self.outputs
                .push(HostOutput::Notice(HostNotice::StartCancelled));
            self.session.fail(id, now);
            self.publish(now);
        }
    }

    fn send(&mut self, message: Message) {
        if self.can_send(&message) {
            self.outputs.push(HostOutput::Send(message));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        protocol::{SubtitleChunk, WebStreamAnswer},
        session::{AUTO_RESUME_STABLE_MS, PREPARE_TIMEOUT_MS},
    };

    fn media() -> Media {
        Media {
            hash: "a".repeat(64),
            bytes: 1024,
        }
    }

    fn guest_presence(web_guest: bool) -> Presence {
        Presence {
            media: Some(media()),
            ready: true,
            duration: 120.0,
            clock_ready: true,
            rtt_ms: 40.0,
            uncertainty_ms: 10.0,
            web_guest,
            ..Default::default()
        }
    }

    fn host_player(now: f64, position: f64, paused: bool) -> PlayerStatus {
        PlayerStatus {
            generation: 1,
            measured_ms: now,
            position,
            duration: 120.0,
            speed: 1.0,
            paused,
            loaded: true,
            ..Default::default()
        }
    }

    fn ready_host(now: f64, web_guest: bool) -> Host {
        let mut host = Host::new(0.0, now);
        host.set_generation(1);
        host.presence_mut().media = Some(media());
        host.player_status(host_player(now, 0.0, true), now);
        host.on_connected(now);
        host.take_outputs();
        host.receive_message(
            Message::Presence(Box::new(guest_presence(web_guest))),
            now,
            now,
        );
        let outputs = host.take_outputs();
        let prep_token = outputs.iter().find_map(|o| match o {
            HostOutput::Player(PlayerCommand::Prepare { token, .. }) => Some(*token),
            _ => None,
        });
        if let Some(token) = prep_token {
            let wire = host.snapshot().unwrap().transition.as_ref().unwrap().id;
            host.player_prepared(token, now + 10.0);
            host.receive_message(Message::Prepared { id: wire }, now + 20.0, now + 20.0);
            host.take_outputs();
        }
        host
    }

    #[test]
    fn approval_accept_reject_and_finish_lifecycle() {
        let mut host = Host::new(0.0, 0.0);
        host.request_approval(1, "Alice".into());
        assert_eq!(
            host.pending_approval(),
            Some(&PendingApproval {
                id: 1,
                name: "Alice".into()
            })
        );
        assert!(host.approve(99, true).is_none());
        assert!(host.pending_approval().is_some());

        let decision = host.approve(1, false).unwrap();
        assert_eq!(
            decision,
            ApprovalDecision {
                id: 1,
                name: "Alice".into(),
                accepted: false
            }
        );
        assert!(host.pending_approval().is_none());

        let mut host = ready_host(0.0, false);
        host.control(Control::Play, Side::Host, 100.0);
        assert!(host.watching());
        host.request_approval(2, "Bob".into());
        let accepted = host.approve(2, true).unwrap();
        assert!(accepted.accepted);
        assert_eq!(accepted.name, "Bob");
        assert!(!host.watching());

        host.request_approval(3, "Carol".into());
        assert!(!host.approval_finished(99));
        assert!(host.approval_finished(3));
        assert!(host.pending_approval().is_none());
    }

    #[test]
    fn prepare_arm_and_scheduled_start_flow() {
        let mut host = ready_host(0.0, false);
        assert!(host.snapshot().unwrap().paused);
        assert!(host.snapshot().unwrap().transition.is_none());

        host.receive_message(Message::Request(Control::Play), 100.0, 100.0);
        let outputs = host.take_outputs();
        let (token, wire) = {
            let token = outputs
                .iter()
                .find_map(|o| match o {
                    HostOutput::Player(PlayerCommand::Prepare { token, .. }) => Some(*token),
                    _ => None,
                })
                .unwrap();
            let wire = host.snapshot().unwrap().transition.as_ref().unwrap().id;
            (token, wire)
        };
        assert!(
            outputs
                .iter()
                .any(|o| matches!(o, HostOutput::Send(Message::State(_))))
        );

        host.player_prepared(token, 110.0);
        host.take_outputs();
        host.receive_message(Message::Prepared { id: wire }, 120.0, 120.0);
        let outputs = host.take_outputs();
        let start_at = host
            .snapshot()
            .unwrap()
            .transition
            .as_ref()
            .unwrap()
            .start_at_ms
            .unwrap();
        assert!(
            !outputs
                .iter()
                .any(|o| matches!(o, HostOutput::Player(PlayerCommand::Schedule { .. }))),
            "host must wait for guest Armed before scheduling local playback"
        );

        host.receive_message(Message::Armed { id: wire }, 140.0, 140.0);
        let outputs = host.take_outputs();
        let scheduled_at = outputs
            .iter()
            .find_map(|o| match o {
                HostOutput::Player(PlayerCommand::Schedule { token: t, at_ms }) if *t == token => {
                    Some(*at_ms)
                }
                _ => None,
            })
            .unwrap();
        assert_eq!(scheduled_at, start_at);
        assert_eq!(host.scheduled_start_ms(), Some(start_at));

        host.player_started(token, start_at, start_at);
        assert_eq!(host.last_start_ms(), Some(start_at));
        assert_eq!(host.last_start_id(), Some(wire));

        host.progress(start_at + 10.0);
        assert!(!host.snapshot().unwrap().paused);
        assert!(host.snapshot().unwrap().transition.is_none());
    }

    #[test]
    fn prepare_timeout_cancels_and_notifies() {
        let mut host = ready_host(0.0, false);
        host.control(Control::Play, Side::Host, 100.0);
        host.take_outputs();
        host.player_status(
            host_player(100.0 + PREPARE_TIMEOUT_MS, 0.0, true),
            100.0 + PREPARE_TIMEOUT_MS,
        );
        let outputs = host.take_outputs();
        assert!(
            outputs
                .iter()
                .any(|o| matches!(o, HostOutput::Notice(HostNotice::StartTimeout)))
        );
        assert!(host.snapshot().unwrap().paused);
        assert!(host.snapshot().unwrap().transition.is_none());
    }

    #[test]
    fn buffering_pauses_and_auto_resumes_after_stability() {
        let mut host = ready_host(0.0, false);
        host.control(Control::Play, Side::Host, 100.0);
        let outputs = host.take_outputs();
        let token = outputs
            .iter()
            .find_map(|o| match o {
                HostOutput::Player(PlayerCommand::Prepare { token, .. }) => Some(*token),
                _ => None,
            })
            .unwrap();
        let wire = host.snapshot().unwrap().transition.as_ref().unwrap().id;
        host.player_prepared(token, 110.0);
        host.receive_message(Message::Prepared { id: wire }, 120.0, 120.0);
        host.receive_message(Message::Armed { id: wire }, 140.0, 140.0);
        let start_at = host.scheduled_start_ms().unwrap();
        host.progress(start_at + 20.0);
        host.take_outputs();
        assert!(!host.snapshot().unwrap().paused);

        let mut buffering_guest = guest_presence(false);
        buffering_guest.buffering = true;
        buffering_guest.blocked = true;
        host.player_status(host_player(start_at + 50.0, 0.05, false), start_at + 50.0);
        host.receive_message(
            Message::Presence(Box::new(buffering_guest)),
            start_at + 50.0,
            start_at + 50.0,
        );
        let outputs = host.take_outputs();
        assert!(host.snapshot().unwrap().paused);
        assert!(host.snapshot().unwrap().waiting_buffer);
        assert!(
            !outputs
                .iter()
                .any(|o| matches!(o, HostOutput::Notice(HostNotice::StartTimeout)))
        );

        let clear_at = start_at + 200.0;
        host.player_status(host_player(clear_at, 0.05, true), clear_at);
        host.receive_message(
            Message::Presence(Box::new(guest_presence(false))),
            clear_at,
            clear_at,
        );
        host.take_outputs();
        assert!(host.snapshot().unwrap().waiting_buffer);

        let resume_at = clear_at + AUTO_RESUME_STABLE_MS;
        host.player_status(host_player(resume_at, 0.05, true), resume_at);
        host.progress(resume_at);
        assert!(!host.snapshot().unwrap().waiting_buffer);
        assert!(
            host.snapshot()
                .unwrap()
                .transition
                .as_ref()
                .is_some_and(|t| t.resume)
        );

        let mut local_buf = host_player(resume_at + 10.0, 0.05, true);
        local_buf.buffering = true;
        host.player_status(local_buf.clone(), resume_at + 10.0);
        assert!(host.presence().buffering);
        local_buf.buffering = false;
        local_buf.measured_ms = resume_at + 20.0;
        host.player_status(local_buf, resume_at + 20.0);
        assert!(host.presence().buffering);
        host.control(Control::Play, Side::Host, resume_at + 30.0);
        assert!(!host.presence().buffering);
    }

    #[test]
    fn buffering_right_after_the_player_started_does_not_cancel_the_start() {
        let mut host = ready_host(0.0, false);
        host.control(Control::Play, Side::Host, 100.0);
        let token = host
            .take_outputs()
            .iter()
            .find_map(|o| match o {
                HostOutput::Player(PlayerCommand::Prepare { token, .. }) => Some(*token),
                _ => None,
            })
            .unwrap();
        let wire = host.snapshot().unwrap().transition.as_ref().unwrap().id;
        host.player_prepared(token, 110.0);
        host.receive_message(Message::Prepared { id: wire }, 120.0, 120.0);
        host.receive_message(Message::Armed { id: wire }, 140.0, 140.0);
        let start_at = host.scheduled_start_ms().unwrap();
        host.player_started(token, start_at, start_at - 1.0);
        host.take_outputs();
        let mut buffering = host_player(start_at - 1.0, 0.0, false);
        buffering.buffering = true;
        buffering.blocked = true;
        host.player_status(buffering, start_at - 1.0);
        assert!(
            !host
                .take_outputs()
                .iter()
                .any(|o| matches!(o, HostOutput::Notice(HostNotice::StartCancelled)))
        );
    }

    #[test]
    fn a_start_reported_after_the_transition_ends_is_still_recorded() {
        let mut host = ready_host(0.0, false);
        host.control(Control::Play, Side::Host, 100.0);
        let token = host
            .take_outputs()
            .iter()
            .find_map(|o| match o {
                HostOutput::Player(PlayerCommand::Prepare { token, .. }) => Some(*token),
                _ => None,
            })
            .unwrap();
        let wire = host.snapshot().unwrap().transition.as_ref().unwrap().id;
        host.player_prepared(token, 110.0);
        host.receive_message(Message::Prepared { id: wire }, 120.0, 120.0);
        host.receive_message(Message::Armed { id: wire }, 140.0, 140.0);
        let start_at = host.scheduled_start_ms().unwrap();
        host.player_status(host_player(start_at + 10.0, 0.01, false), start_at + 10.0);
        host.progress(start_at + 10.0);
        assert!(host.snapshot().unwrap().transition.is_none());
        host.player_started(token, start_at, start_at + 20.0);
        assert_eq!(host.last_start_id(), Some(wire));
        assert_eq!(host.scheduled_start_ms(), Some(start_at));
    }

    #[test]
    fn buffering_after_a_finished_start_waits_instead_of_cancelling_playback() {
        let mut host = ready_host(0.0, false);
        host.control(Control::Play, Side::Host, 100.0);
        let outputs = host.take_outputs();
        let token = outputs
            .iter()
            .find_map(|o| match o {
                HostOutput::Player(PlayerCommand::Prepare { token, .. }) => Some(*token),
                _ => None,
            })
            .unwrap();
        let wire = host.snapshot().unwrap().transition.as_ref().unwrap().id;
        host.player_prepared(token, 110.0);
        host.receive_message(Message::Prepared { id: wire }, 120.0, 120.0);
        host.receive_message(Message::Armed { id: wire }, 140.0, 140.0);
        let start_at = host.scheduled_start_ms().unwrap();
        host.player_started(token, start_at, start_at);
        host.player_status(host_player(start_at + 10.0, 0.01, false), start_at + 10.0);
        host.progress(start_at + 10.0);
        assert!(!host.snapshot().unwrap().paused);
        assert!(host.snapshot().unwrap().transition.is_none());
        host.take_outputs();

        let buffered_at = start_at + 5_000.0;
        let mut buffering = host_player(buffered_at, 0.5, false);
        buffering.buffering = true;
        buffering.blocked = true;
        host.player_status(buffering, buffered_at);
        let outputs = host.take_outputs();
        assert!(
            !outputs
                .iter()
                .any(|o| matches!(o, HostOutput::Notice(HostNotice::StartCancelled))),
            "mid movie buffering must not cancel the start that already finished"
        );
        assert!(host.snapshot().unwrap().paused);
        assert!(
            host.snapshot().unwrap().waiting_buffer,
            "buffering must latch the room so it resumes by itself"
        );

        let clear_at = buffered_at + 200.0;
        host.player_status(host_player(clear_at, 0.5, true), clear_at);
        let recovered_at = clear_at + BUFFER_MIN_CLEAR_MS;
        host.player_status(host_player(recovered_at, 0.5, true), recovered_at);
        assert!(!host.presence().buffering);
        let resume_at = recovered_at + AUTO_RESUME_STABLE_MS;
        host.player_status(host_player(resume_at, 0.5, true), resume_at);
        host.progress(resume_at);
        assert!(
            host.snapshot()
                .unwrap()
                .transition
                .as_ref()
                .is_some_and(|t| t.resume),
            "the buffering latch must auto resume playback"
        );
    }

    #[test]
    fn player_error_keeps_presence_unready_until_a_healthy_status_arrives() {
        let mut host = ready_host(0.0, false);
        assert!(host.presence().ready);
        host.player_error(100.0);
        assert!(!host.presence().ready);
        assert!(host.presence().blocked);
        assert!(host.snapshot().unwrap().host.blocked);

        host.heartbeat(150.0);
        assert!(!host.presence().ready);
        assert!(host.snapshot().unwrap().host.blocked);

        host.begin_loading(2, 200.0);
        host.set_generation(2);
        host.set_media_loaded(media(), 250.0);
        let mut status = host_player(300.0, 0.0, true);
        status.generation = 2;
        host.player_status(status, 300.0);
        assert!(host.presence().ready);
        assert!(!host.presence().blocked);
    }

    #[test]
    fn disconnect_and_peer_left_pause_and_reset_state() {
        let mut host = ready_host(0.0, false);
        host.control(Control::Play, Side::Host, 100.0);
        host.take_outputs();
        assert!(host.watching());

        host.on_disconnected(200.0);
        let outputs = host.take_outputs();
        assert!(!host.is_connected());
        assert!(host.snapshot().is_none());
        assert!(host.scheduled_start_ms().is_none());
        assert!(host.watching());
        assert!(
            outputs
                .iter()
                .any(|o| matches!(o, HostOutput::Player(PlayerCommand::Pause { paused: true })))
        );

        host.on_connected(300.0);
        let outputs = host.take_outputs();
        assert!(host.is_connected());
        assert!(
            outputs
                .iter()
                .any(|o| matches!(o, HostOutput::Notice(HostNotice::Reconnected)))
        );

        host.on_peer_left(400.0);
        assert!(!host.is_connected());
        assert!(host.peer_left());
    }

    #[test]
    fn ping_pong_answers_with_host_timestamps_and_invalid_message_disconnects() {
        let mut host = ready_host(0.0, false);
        host.receive_message(Message::Ping { sent_ms: 123.5 }, 500.0, 502.0);
        let outputs = host.take_outputs();
        assert!(outputs.iter().any(|o| matches!(
            o,
            HostOutput::Send(Message::Pong {
                sent_ms,
                received_ms,
                sent_host_ms,
            }) if (*sent_ms - 123.5).abs() < 1e-9
                && (*received_ms - 500.0).abs() < 1e-9
                && (*sent_host_ms - 502.0).abs() < 1e-9
        )));

        host.receive_message(
            Message::Pong {
                sent_ms: 1.0,
                received_ms: 2.0,
                sent_host_ms: 3.0,
            },
            600.0,
            600.0,
        );
        let outputs = host.take_outputs();
        assert!(!host.is_connected());
        assert!(outputs.iter().any(|o| matches!(o, HostOutput::Disconnect)));
    }

    #[test]
    fn an_older_desktop_guest_is_outdated_only_after_announcing_itself() {
        let mut host = Host::new(0.0, 0.0);
        assert!(host.presence().can_negotiate_stream());
        host.on_connected(0.0);
        assert!(!host.guest_outdated());

        let announce = |host: &mut Host, presence: Presence| {
            host.receive_message(Message::Presence(Box::new(presence)), 10.0, 10.0);
        };
        announce(&mut host, guest_presence(false));
        assert!(host.guest_outdated());
        host.receive_message(Message::StreamRequest, 20.0, 20.0);
        assert!(host.is_connected());

        announce(&mut host, guest_presence(true));
        assert!(!host.guest_outdated());
        announce(
            &mut host,
            Presence {
                webrtc_stream: true,
                ..guest_presence(false)
            },
        );
        assert!(!host.guest_outdated());

        announce(&mut host, guest_presence(false));
        host.on_disconnected(30.0);
        assert!(!host.guest_outdated());
    }

    #[test]
    fn web_guest_gating_for_subtitles_and_web_stream() {
        let mut host = ready_host(0.0, false);
        let chunk = SubtitleChunk {
            id: 1,
            name: "sub.vtt".into(),
            index: 0,
            total: 1,
            data: "WEBVTT\n".into(),
            track: None,
        };
        let sdp = "v=0\r\no=- 1 2 IN IP4 127.0.0.1\r\na=fingerprint:sha-256 AA:BB\r\n".to_owned();
        let answer = WebStreamAnswer {
            id: 1,
            sdp: sdp.clone(),
            media: media(),
            file_name: "movie.mp4".into(),
            duration: 120.0,
            chunk_size: 256 * 1024,
            hash_table_digest: "b".repeat(64),
            mse: None,
            subtitle_tracks: Vec::new(),
        };

        assert!(!host.guest_is_web());
        assert!(!host.can_send(&Message::SubtitleChunk(Box::new(chunk.clone()))));
        assert!(!host.can_send(&Message::SubtitleClear));
        assert!(!host.can_send(&Message::SubtitleFailed { track: 0 }));
        assert!(host.can_send(&Message::WebStreamAnswer(Box::new(answer.clone()))));
        assert!(host.can_send(&Message::StreamRequest));

        host.receive_message(Message::SubtitleRequest { track: 0 }, 100.0, 100.0);
        host.receive_message(
            Message::WebStreamOffer(Box::new(WebStreamOffer {
                id: 7,
                sdp: sdp.clone(),
            })),
            100.0,
            100.0,
        );
        let outputs = host.take_outputs();
        assert!(host.is_connected());
        assert!(
            !outputs
                .iter()
                .any(|o| matches!(o, HostOutput::SubtitleRequest { .. }))
        );
        assert!(
            outputs
                .iter()
                .any(|o| matches!(o, HostOutput::WebStreamOffer(o) if o.id == 7))
        );

        host.receive_message(
            Message::Presence(Box::new(guest_presence(true))),
            150.0,
            150.0,
        );
        let outputs = host.take_outputs();
        assert!(host.guest_is_web());
        assert!(
            outputs
                .iter()
                .any(|o| matches!(o, HostOutput::WebGuestJoined))
        );
        assert!(host.can_send(&Message::SubtitleChunk(Box::new(chunk))));
        assert!(host.can_send(&Message::SubtitleClear));
        assert!(host.can_send(&Message::SubtitleFailed { track: 0 }));
        assert!(host.can_send(&Message::WebStreamAnswer(Box::new(answer))));

        host.receive_message(
            Message::Presence(Box::new(guest_presence(true))),
            200.0,
            200.0,
        );
        let outputs = host.take_outputs();
        assert!(
            !outputs
                .iter()
                .any(|o| matches!(o, HostOutput::WebGuestJoined))
        );

        host.receive_message(Message::SubtitleRequest { track: 2 }, 210.0, 210.0);
        host.receive_message(
            Message::WebStreamOffer(Box::new(WebStreamOffer { id: 8, sdp })),
            220.0,
            220.0,
        );
        let outputs = host.take_outputs();
        assert!(
            outputs
                .iter()
                .any(|o| matches!(o, HostOutput::SubtitleRequest { track: 2 }))
        );
        assert!(
            outputs
                .iter()
                .any(|o| matches!(o, HostOutput::WebStreamOffer(o) if o.id == 8))
        );
    }

    #[test]
    fn playback_correction_emits_speed_and_seek() {
        let mut host = ready_host(0.0, false);
        host.player_status(host_player(1000.0, 2.0, true), 1000.0);
        host.take_outputs();
        host.correct(1000.0);
        host.player_status(host_player(1250.0, 2.0, true), 1250.0);
        host.take_outputs();
        host.correct(1250.0);
        let outputs = host.take_outputs();
        assert!(
            outputs
                .iter()
                .any(|o| matches!(o, HostOutput::Player(PlayerCommand::Seek { position }) if *position == 0.0))
        );

        host.control(Control::Play, Side::Host, 2000.0);
        let outputs = host.take_outputs();
        let token = outputs
            .iter()
            .find_map(|o| match o {
                HostOutput::Player(PlayerCommand::Prepare { token, .. }) => Some(*token),
                _ => None,
            })
            .unwrap();
        let wire = host.snapshot().unwrap().transition.as_ref().unwrap().id;
        host.player_prepared(token, 2010.0);
        host.receive_message(Message::Prepared { id: wire }, 2020.0, 2020.0);
        host.receive_message(Message::Armed { id: wire }, 2040.0, 2040.0);
        let start_at = host.scheduled_start_ms().unwrap();
        host.player_started(token, start_at, start_at);
        host.player_status(host_player(start_at + 600.0, 0.6, false), start_at + 600.0);
        host.progress(start_at + 600.0);
        host.take_outputs();
        assert!(!host.snapshot().unwrap().paused);

        let mut saw_speed = false;
        for step in 0..10 {
            let t = start_at + 600.0 + step as f64 * 50.0;
            let expected = (t - start_at) / 1000.0;
            host.player_status(host_player(t, expected - 0.2, false), t);
            host.take_outputs();
            host.correct(t);
            if host.take_outputs().iter().any(
                |o| matches!(o, HostOutput::Player(PlayerCommand::Speed { speed }) if *speed > 1.0),
            ) {
                saw_speed = true;
                break;
            }
        }
        assert!(saw_speed);
    }
}
