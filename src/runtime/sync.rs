use super::{Role, Worker};
use crate::{
    host::{HostNotice, HostOutput, PlayerCommand as CorePlayerCommand, PlayerStatus},
    player,
    protocol::{Control, Side, StreamProgress},
    stream::{CHUNK_SIZE, StreamPhase},
};
use std::time::{Duration, Instant};
use sync2gether_core::{
    driver::BufferHint,
    guest::{GuestNotice, GuestOutput},
};

const BUFFER_FALLBACK_BYTES: u64 = (CHUNK_SIZE as u64) * 2;

pub(super) fn to_host_player_status(status: &player::Status) -> PlayerStatus {
    PlayerStatus {
        generation: status.generation,
        measured_ms: status.measured_ms,
        position: status.position,
        duration: status.duration,
        speed: status.speed,
        paused: status.paused,
        seeking: status.seeking,
        loaded: status.loaded,
        buffering: status.buffering,
        blocked: status.blocked,
        ended: status.ended,
        cache_time: status.cache_time,
    }
}

impl Worker {
    fn apply_player_command(&mut self, command: CorePlayerCommand) {
        match command {
            CorePlayerCommand::Prepare { token, position } => {
                self.player(player::Command::Prepare {
                    id: token,
                    position,
                });
            }
            CorePlayerCommand::Schedule { token, at_ms } => {
                let delay = (at_ms - self.now()).max(0.0);
                let at = Instant::now() + Duration::from_secs_f64(delay / 1000.0);
                self.player(player::Command::Schedule { id: token, at });
            }
            CorePlayerCommand::Pause { paused } => {
                self.player(player::Command::Pause(paused));
            }
            CorePlayerCommand::Seek { position } => {
                self.player(player::Command::Seek(position));
            }
            CorePlayerCommand::Speed { speed } => {
                self.player(player::Command::Speed(speed));
            }
        }
    }

    pub(super) fn sync_host_inputs(&mut self) {
        self.host.set_generation(self.generation);
        self.host.set_fatal_error(self.fatal_error.is_some());
        self.host
            .set_stream_errored(matches!(self.view.stream.phase, StreamPhase::Error(_)));
        let streaming = self.view.stream.active;
        let web_stream = self.local_media.is_some();
        let web_remux = web_stream && crate::stream::ffmpeg::is_available();
        let presence = self.host.presence_mut();
        presence.media = self.presence.media.clone();
        presence.file_name = self.presence.file_name.clone();
        presence.loading = self.presence.loading;
        presence.verification = self.presence.verification;
        presence.streaming = streaming;
        presence.web_stream = web_stream;
        presence.web_remux = web_remux;
        presence.stream_invite = self.stream_invited;
    }

    pub(super) fn flush_host(&mut self) {
        let outputs = self.host.take_outputs();
        self.presence = self.host.presence().clone();
        self.snapshot = self.host.snapshot().cloned();
        self.view.watching = self.host.watching();
        self.view.peer_left = self.host.peer_left();
        self.view.scheduled_start_ms = self.host.scheduled_start_ms();
        self.view.last_start_ms = self.host.last_start_ms();
        self.view.last_start_id = self.host.last_start_id();
        if self.view.stream.phase == StreamPhase::Complete
            && let Some(state) = self.host.snapshot()
            && state.guest.media.is_some()
            && state.guest.media != state.host.media
        {
            self.stop_stream(false);
        }
        for output in outputs {
            match output {
                HostOutput::Send(message) => self.send(message),
                HostOutput::Player(command) => self.apply_player_command(command),
                HostOutput::Notice(notice) => {
                    let errors = &crate::i18n::text().errors;
                    self.view.notice = Some(match notice {
                        HostNotice::Reconnected => errors.reconnected.into(),
                        HostNotice::StartCancelled => errors.start_cancelled.into(),
                        HostNotice::StartTimeout => errors.start_timeout.into(),
                    });
                }
                HostOutput::ClearNotice => self.view.notice = None,
                HostOutput::Disconnect => self.disconnected(),
                HostOutput::WebGuestJoined => {
                    self.queue_shared_subtitle();
                    self.drain_subtitle_outbox();
                }
                HostOutput::WebStreamOffer(offer) => self.handle_web_stream_offer(*offer),
                HostOutput::StreamStop { id, ended } => self.handle_stream_stop(id, ended),
                HostOutput::SubtitleRequest { track } => self.request_embedded_subtitle(track),
            }
        }
    }

    pub(super) fn sync_guest_inputs(&mut self) {
        self.refresh_stream_cache_stats();
        self.guest.set_generation(self.generation);
        self.guest.set_fatal_error(self.fatal_error.is_some());
        self.guest
            .set_player(to_host_player_status(&self.view.player));
        let stream_active = self.guest_stream.as_ref().is_some_and(|session| {
            self.view.stream.phase != StreamPhase::Complete && !session.cache.is_complete()
        });
        self.guest.set_buffer_hint(BufferHint {
            stream_active,
            stream_reconnecting: self.view.stream.phase == StreamPhase::Reconnecting,
            stream_errored: matches!(self.view.stream.phase, StreamPhase::Error(_)),
            buffered_secs: self.view.stream.buffered_seconds(),
            buffered_ahead_bytes: self.view.stream.buffered_ahead_bytes,
            fallback_bytes: BUFFER_FALLBACK_BYTES,
            web_mode: false,
        });
        let streaming = self.view.stream.active || self.guest_stream.is_some();
        let stream_progress = if self.guest_stream.is_some()
            || (self.view.stream.active && !self.view.stream.is_sender)
        {
            let s = &self.view.stream;
            Some(StreamProgress {
                cached_bytes: s.cached_bytes,
                total_bytes: s.total_bytes,
                transfer_bps: s.transfer_bps,
                link_bps: s.link_bps,
                buffered_ahead_bytes: s.buffered_ahead_bytes,
                reconnecting: matches!(
                    s.phase,
                    StreamPhase::Reconnecting | StreamPhase::Connecting | StreamPhase::Probing
                ),
                complete: s.phase == StreamPhase::Complete,
                cached_ranges: s.cached_ranges.clone(),
            })
        } else {
            None
        };
        let presence = self.guest.presence_mut();
        presence.media = self.presence.media.clone();
        presence.file_name = self.presence.file_name.clone();
        presence.loading = self.presence.loading;
        presence.verification = self.presence.verification;
        presence.streaming = streaming;
        presence.web_stream = false;
        presence.web_remux = false;
        presence.stream_progress = stream_progress;
    }

    pub(super) fn flush_guest(&mut self) {
        let outputs = self.guest.take_outputs();
        self.presence = self.guest.presence().clone();
        self.snapshot = self.guest.snapshot().cloned();
        self.view.watching = self.guest.watching();
        self.view.peer_left = self.guest.peer_left();
        self.view.scheduled_start_ms = self.guest.scheduled_start_ms();
        self.view.last_start_ms = self.guest.last_start_ms();
        self.view.last_start_id = self.guest.last_start_id();
        if let Some(session) = &self.guest_stream
            && let Some(state) = self.guest.snapshot()
            && let Some(host_media) = &state.host.media
            && host_media != &session.media
        {
            self.stop_stream(false);
        }
        for output in outputs {
            match output {
                GuestOutput::Send(message) => self.send(message),
                GuestOutput::Player(command) => self.apply_player_command(command),
                GuestOutput::Notice(notice) => {
                    let errors = &crate::i18n::text().errors;
                    self.view.notice = Some(match notice {
                        GuestNotice::Reconnected => errors.reconnected.into(),
                        GuestNotice::StartCancelled => errors.start_cancelled.into(),
                    });
                }
                GuestOutput::ClearNotice => self.view.notice = None,
                GuestOutput::Disconnect => self.disconnected(),
                GuestOutput::WebStreamAnswer(answer) => self.handle_web_stream_answer(*answer),
                GuestOutput::StreamStop { id, ended } => self.handle_stream_stop(id, ended),
                GuestOutput::SubtitleChunk(_)
                | GuestOutput::SubtitleClear
                | GuestOutput::SubtitleFailed { .. } => {}
            }
        }
    }

    pub(super) fn control(&mut self, control: Control) {
        self.control_by(control, Side::Host);
    }

    pub(super) fn control_by(&mut self, control: Control, by: Side) {
        match self.view.role {
            Role::Host => {
                self.sync_host_inputs();
                self.host.control(control, by, self.now());
                self.flush_host();
            }
            Role::Guest => {
                self.sync_guest_inputs();
                self.guest.control(control, self.now());
                self.flush_guest();
            }
            Role::Local => {
                if !control.valid() {
                    return;
                }
                self.view.notice = None;
                match control {
                    Control::Play => {
                        self.view.watching = true;
                        self.player(player::Command::Pause(false));
                    }
                    Control::Pause => self.player(player::Command::Pause(true)),
                    Control::Seek(p) => {
                        self.player(player::Command::Seek(p.min(self.view.player.duration)));
                    }
                }
            }
        }
    }

    pub(super) fn player_event(&mut self, event: player::Event) {
        let now = self.now();
        match self.view.role {
            Role::Host => {
                self.sync_host_inputs();
                match event {
                    player::Event::Status(status) => {
                        if status.generation == self.generation {
                            self.view.player = status.clone();
                        }
                        self.host.player_status(to_host_player_status(&status), now);
                    }
                    player::Event::Prepared { id } => self.host.player_prepared(id, now),
                    player::Event::Started { id, at } => {
                        let local = at.duration_since(self.origin).as_secs_f64() * 1000.0;
                        self.host.player_started(id, local, now);
                    }
                    player::Event::Missed { id } => self.host.player_missed(id, now),
                    player::Event::Unavailable(error) => {
                        self.fatal_error = Some(error);
                        self.host.player_unavailable(now);
                    }
                    player::Event::Error(error) => {
                        self.view.error = Some(error);
                        self.host.player_error(now);
                    }
                }
                self.flush_host();
            }
            Role::Guest => {
                self.sync_guest_inputs();
                match event {
                    player::Event::Status(status) => {
                        if status.generation == self.generation {
                            self.view.player = status.clone();
                        }
                        self.guest
                            .player_status(to_host_player_status(&status), now);
                    }
                    player::Event::Prepared { id } => self.guest.player_prepared(id, now),
                    player::Event::Started { id, at } => {
                        let local = at.duration_since(self.origin).as_secs_f64() * 1000.0;
                        self.guest.player_started(id, local, now);
                    }
                    player::Event::Missed { id } => self.guest.player_missed(id, now),
                    player::Event::Unavailable(error) => {
                        self.fatal_error = Some(error);
                        self.guest.player_unavailable(now);
                    }
                    player::Event::Error(error) => {
                        self.view.error = Some(error);
                        self.guest.player_error(now);
                    }
                }
                self.flush_guest();
            }
            Role::Local => match event {
                player::Event::Status(status) if status.generation == self.generation => {
                    if status.loaded
                        && !self.view.loading
                        && (!self.view.player.loaded
                            || self.view.player.generation != status.generation)
                    {
                        self.view.watching = true;
                    }
                    self.view.player = status;
                }
                player::Event::Unavailable(error) => {
                    self.fatal_error = Some(error);
                    self.control(Control::Pause);
                }
                player::Event::Error(error) => {
                    self.view.error = Some(error);
                    self.control(Control::Pause);
                }
                _ => {}
            },
        }
    }

    #[cfg(test)]
    pub(super) fn refresh_presence(&mut self) {
        let now = self.now();
        match self.view.role {
            Role::Host => {
                self.sync_host_inputs();
                self.host.refresh_presence(now);
                self.presence = self.host.presence().clone();
            }
            Role::Guest => {
                self.sync_guest_inputs();
                self.guest.refresh_presence(now);
                self.presence = self.guest.presence().clone();
            }
            Role::Local => {}
        }
    }

    pub(super) fn progress(&mut self) {
        if self.view.role == Role::Local {
            return;
        }
        self.check_stream_timeout();
        match self.view.role {
            Role::Host => {
                self.sync_host_inputs();
                self.host.progress(self.now());
                self.flush_host();
            }
            Role::Guest => {
                self.sync_guest_inputs();
                self.guest.progress(self.now());
                self.flush_guest();
            }
            Role::Local => {}
        }
    }

    pub(super) fn correct(&mut self) {
        match self.view.role {
            Role::Host => {
                self.sync_host_inputs();
                self.host.correct(self.now());
                self.flush_host();
            }
            Role::Guest => {
                self.sync_guest_inputs();
                self.guest.correct(self.now());
                self.flush_guest();
            }
            Role::Local => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Media;

    fn guest_worker(now: Instant) -> Worker {
        let (player, _commands) = player::Player::test_channel();
        let mut worker = Worker::new(player, now);
        worker.view.role = Role::Guest;
        worker.view.connected = true;
        worker.set_generation(1);
        worker.presence.media = Some(Media {
            hash: "a".repeat(64),
            bytes: 4096,
        });
        worker.view.player = player::Status {
            generation: 1,
            measured_ms: worker.now(),
            duration: 60.0,
            loaded: true,
            ..Default::default()
        };
        worker
    }

    fn status(now: f64) -> player::Status {
        player::Status {
            generation: 1,
            measured_ms: now,
            duration: 60.0,
            loaded: true,
            ..Default::default()
        }
    }

    #[test]
    fn a_guest_player_error_lasts_until_the_player_is_healthy() {
        let now = Instant::now();
        let mut worker = guest_worker(now);
        worker.refresh_presence();
        assert!(worker.presence.ready);

        worker.player_event(player::Event::Error("falha".into()));
        assert!(!worker.presence.ready);
        assert!(worker.presence.blocked);

        worker.player_event(player::Event::Status(status(worker.now())));
        assert!(worker.presence.ready);
        assert!(!worker.presence.blocked);
    }

    #[test]
    fn a_guest_player_error_does_not_follow_the_next_generation() {
        let now = Instant::now();
        let mut worker = guest_worker(now);
        worker.player_event(player::Event::Error("falha".into()));
        assert!(worker.guest.is_player_failed());
        worker.set_generation(worker.generation + 1);
        assert!(!worker.guest.is_player_failed());
    }
}
