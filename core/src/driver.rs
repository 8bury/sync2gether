use crate::{
    protocol::{Media, Snapshot},
    sync::{Clock, Controller, Correction},
};
use serde::{Deserialize, Serialize};

pub const STATUS_FRESH_MS: f64 = 1500.0;
pub const CORRECT_FRESH_MS: f64 = 350.0;
pub const BUFFER_RESUME_SECS: f64 = 3.0;
pub const BUFFER_MIN_CLEAR_MS: f64 = 1200.0;
pub const BUFFER_STREAM_CLEAR_WAIT_MS: f64 = 4000.0;
pub const BUFFER_MAX_RECOVERY_MS: f64 = 12_000.0;
pub const BUFFER_MIN_AHEAD_SECS: f64 = 0.25;
pub const MIN_SCHEDULE_LEAD_MS: f64 = 50.0;
pub const MAX_SCHEDULE_LEAD_MS: f64 = 60_000.0;
pub const LATE_START_MS: f64 = 100.0;
pub const START_GRACE_MS: f64 = 1500.0;

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct PlayerStatus {
    pub generation: u64,
    pub measured_ms: f64,
    pub position: f64,
    pub duration: f64,
    pub speed: f64,
    pub paused: bool,
    pub seeking: bool,
    pub loaded: bool,
    pub buffering: bool,
    pub blocked: bool,
    pub ended: bool,
    #[serde(alias = "buffered_until")]
    pub cache_time: f64,
}

impl Default for PlayerStatus {
    fn default() -> Self {
        Self {
            generation: 0,
            measured_ms: 0.0,
            position: 0.0,
            duration: 0.0,
            speed: 1.0,
            paused: true,
            seeking: false,
            loaded: false,
            buffering: false,
            blocked: false,
            ended: false,
            cache_time: 0.0,
        }
    }
}

impl PlayerStatus {
    pub fn position_at(&self, now: f64) -> f64 {
        (self.position
            + if self.paused || self.seeking || self.blocked {
                0.0
            } else {
                ((now - self.measured_ms) / 1000.0).max(0.0) * self.speed
            })
        .min(self.duration)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlayerCommand {
    Prepare { token: u64, position: f64 },
    Schedule { token: u64, at_ms: f64 },
    Pause { paused: bool },
    Seek { position: f64 },
    Speed { speed: f64 },
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BufferHint {
    pub stream_active: bool,
    pub stream_reconnecting: bool,
    pub stream_errored: bool,
    pub buffered_secs: Option<f64>,
    pub buffered_ahead_bytes: u64,
    pub fallback_bytes: u64,
    pub web_mode: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum BufferLatch {
    #[default]
    Idle,
    Active,
    Recovering(f64),
}

impl BufferLatch {
    pub fn clear_on_play(&mut self, buffering: bool) {
        if !buffering && matches!(self, Self::Recovering(_)) {
            *self = Self::Idle;
        }
    }

    pub fn update(&mut self, p: &PlayerStatus, hint: BufferHint, now: f64) -> bool {
        let stalled =
            hint.stream_active && hint.stream_reconnecting && hint.buffered_ahead_bytes == 0;
        if !p.loaded || p.ended || (hint.stream_errored && !p.buffering) {
            *self = Self::Idle;
        } else if p.buffering || stalled {
            *self = Self::Active;
        } else {
            if matches!(self, Self::Active) {
                *self = Self::Recovering(now);
            }
            if let Self::Recovering(cleared_at) = *self {
                let demux_ahead = (p.cache_time - p.position).max(0.0);
                let remaining = if p.duration > 0.0 {
                    (p.duration - p.position - 0.5).max(0.0)
                } else {
                    BUFFER_RESUME_SECS
                };
                let target_secs = BUFFER_RESUME_SECS.min(remaining.max(0.5));
                let waited = now - cleared_at;
                let recovered = if hint.web_mode {
                    let near_end = p.duration > 0.0 && p.position + 1.0 >= p.duration;
                    demux_ahead >= target_secs.min(2.0)
                        || near_end
                        || (waited >= BUFFER_STREAM_CLEAR_WAIT_MS
                            && demux_ahead > BUFFER_MIN_AHEAD_SECS)
                        || waited >= BUFFER_MAX_RECOVERY_MS
                } else if hint.stream_active {
                    let cache_ok = hint
                        .buffered_secs
                        .map_or(hint.buffered_ahead_bytes >= hint.fallback_bytes, |secs| {
                            secs >= target_secs
                        });
                    !hint.stream_reconnecting
                        && (cache_ok
                            || demux_ahead >= target_secs
                            || (waited >= BUFFER_STREAM_CLEAR_WAIT_MS
                                && hint.buffered_ahead_bytes > 0)
                            || waited >= BUFFER_MAX_RECOVERY_MS)
                } else {
                    demux_ahead >= target_secs.min(2.0) || waited >= BUFFER_MIN_CLEAR_MS
                };
                if recovered {
                    *self = Self::Idle;
                }
            }
        }
        p.loaded && !p.ended && !matches!(self, Self::Idle)
    }
}

#[derive(Clone, Debug, Default)]
pub struct WatchingTracker {
    pub watching: bool,
    pub media: Option<Media>,
}

impl WatchingTracker {
    pub fn reset(&mut self) {
        self.watching = false;
        self.media = None;
    }

    pub fn update(&mut self, previous: Option<&Snapshot>, state: &Snapshot) {
        let media_changed = previous.is_some_and(|old| {
            let host_changed = old.host.media != state.host.media
                && !(old.host.media.is_none()
                    && state.host.media.is_some()
                    && state.host.media == self.media);
            let guest_changed = old.guest.media != state.guest.media
                && !(old.guest.media.is_none()
                    && state.guest.media.is_some()
                    && state.guest.media == self.media);
            host_changed || guest_changed
        });
        let switched_away = self.media.as_ref().is_some_and(|watching| {
            state.host.media.as_ref().is_some_and(|m| m != watching)
                || state.guest.media.as_ref().is_some_and(|m| m != watching)
        });
        if media_changed
            || switched_away
            || (self.watching && (state.host.loading || state.guest.loading))
        {
            self.reset();
        }
        if !state.paused || state.transition.as_ref().is_some_and(|t| t.resume) {
            self.watching = true;
            self.media = state.host.media.clone();
        }
    }
}

pub struct PlayerDriver {
    controller: Controller,
    speed: f64,
    pub requested: Option<u64>,
    player_token: u64,
    player_operation: Option<(u64, u64)>,
    pub prepared: Option<u64>,
    pub scheduled: Option<u64>,
    pub starting: Option<u64>,
    last_pause: Option<u64>,
    pub failed: Option<u64>,
    pub scheduled_start_ms: Option<f64>,
    pub start_deadline_ms: Option<f64>,
    pub last_start_ms: Option<f64>,
    pub last_start_id: Option<u64>,
}

impl Default for PlayerDriver {
    fn default() -> Self {
        Self {
            controller: Controller::default(),
            speed: 1.0,
            requested: None,
            player_token: 0,
            player_operation: None,
            prepared: None,
            scheduled: None,
            starting: None,
            last_pause: None,
            failed: None,
            scheduled_start_ms: None,
            start_deadline_ms: None,
            last_start_ms: None,
            last_start_id: None,
        }
    }
}

impl PlayerDriver {
    pub fn reset_operation(&mut self, now: f64, emit: &mut impl FnMut(PlayerCommand)) {
        self.requested = None;
        self.player_operation = None;
        self.prepared = None;
        self.scheduled = None;
        self.starting = None;
        self.scheduled_start_ms = None;
        self.start_deadline_ms = None;
        self.last_pause = None;
        self.controller.reset(now);
        emit(PlayerCommand::Pause { paused: true });
        self.set_speed(1.0, emit);
    }

    pub fn clear_operation(&mut self) {
        self.requested = None;
        self.prepared = None;
        self.starting = None;
        self.start_deadline_ms = None;
    }

    pub fn on_disconnected(&mut self, now: f64, emit: &mut impl FnMut(PlayerCommand)) {
        self.reset_operation(now, emit);
        self.last_start_ms = None;
        self.last_start_id = None;
        self.failed = None;
        self.scheduled_start_ms = None;
    }

    pub fn begin_prepare(
        &mut self,
        id: u64,
        position: f64,
        now: f64,
        emit: &mut impl FnMut(PlayerCommand),
    ) -> bool {
        if self.requested == Some(id) {
            return false;
        }
        self.reset_operation(now, emit);
        self.requested = Some(id);
        self.player_token += 1;
        self.player_operation = Some((self.player_token, id));
        emit(PlayerCommand::Prepare {
            token: self.player_token,
            position,
        });
        self.speed = 1.0;
        true
    }

    pub fn arm_schedule(
        &mut self,
        id: u64,
        start_host_ms: f64,
        at_ms: f64,
        emit: &mut impl FnMut(PlayerCommand),
    ) {
        let token = self.player_operation.map_or(0, |(token, _)| token);
        self.scheduled = Some(id);
        self.starting = Some(id);
        self.scheduled_start_ms = Some(start_host_ms);
        self.start_deadline_ms = Some(at_ms);
        emit(PlayerCommand::Schedule { token, at_ms });
    }

    pub fn on_paused(&mut self, revision: u64, now: f64, emit: &mut impl FnMut(PlayerCommand)) {
        if self.last_pause != Some(revision) {
            self.reset_operation(now, emit);
            self.last_pause = Some(revision);
        }
    }

    pub fn player_prepared(&mut self, token: u64) -> Option<u64> {
        if let Some((current, wire)) = self.player_operation
            && current == token
            && self.requested == Some(wire)
        {
            self.prepared = Some(wire);
            return Some(wire);
        }
        None
    }

    pub fn player_started(&mut self, token: u64, at_ms: f64, clock: &Clock, now: f64) -> bool {
        if let Some((current, wire)) = self.player_operation
            && current == token
            && self.scheduled == Some(wire)
        {
            self.last_start_ms = clock.host_now(at_ms);
            self.last_start_id = Some(wire);
            self.starting = None;
            self.controller.reset(now.max(at_ms));
            return true;
        }
        false
    }

    pub fn player_missed(&self, token: u64) -> Option<u64> {
        self.player_operation
            .filter(|(current, _)| *current == token)
            .map(|(_, wire)| wire)
    }

    pub fn fail_operation(
        &mut self,
        id: u64,
        now: f64,
        emit: &mut impl FnMut(PlayerCommand),
    ) -> bool {
        if self.requested != Some(id) && self.scheduled != Some(id) {
            return false;
        }
        self.reset_operation(now, emit);
        self.failed = Some(id);
        true
    }

    pub fn correct(
        &mut self,
        state: Option<&Snapshot>,
        player: &PlayerStatus,
        ready: bool,
        clock: &Clock,
        now: f64,
        emit: &mut impl FnMut(PlayerCommand),
    ) {
        let Some(state) = state else {
            return;
        };
        if state.transition.is_some()
            || !ready
            || player.seeking
            || now - player.measured_ms > CORRECT_FRESH_MS
        {
            self.set_speed(1.0, emit);
            return;
        }
        let Some(host_now) = clock.host_now(now) else {
            self.set_speed(1.0, emit);
            return;
        };
        let matched = state.host.media.is_some() && state.host.media == state.guest.media;
        if !matched {
            self.set_speed(1.0, emit);
            return;
        }
        let actual = player.position_at(now);
        let target = state.position_at(host_now);
        match self.controller.update(actual, target, state.paused, now) {
            Correction::Seek(p) => {
                emit(PlayerCommand::Seek {
                    position: p.min(player.duration),
                });
                self.set_speed(1.0, emit);
            }
            Correction::Speed(speed) => self.set_speed(speed, emit),
            Correction::None => self.set_speed(1.0, emit),
        }
    }

    fn set_speed(&mut self, speed: f64, emit: &mut impl FnMut(PlayerCommand)) {
        if (self.speed - speed).abs() > 0.0001 {
            emit(PlayerCommand::Speed { speed });
            self.speed = speed;
        }
    }
}
