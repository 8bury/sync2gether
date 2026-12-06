use std::collections::{BTreeMap, VecDeque};
use sync2gether_core::{
    datachannel::{MseSegmentInfo, decode_mse_index},
    protocol::StreamProgress,
};

pub const MAX_IN_FLIGHT: usize = 3;
pub const NEED_AHEAD: u32 = 8;
pub const KEEP_BEHIND: u32 = 2;
pub const MIN_BUDGET: u64 = 32 * 1024 * 1024;
const RANGE_BUCKETS: u64 = 1000;
const MAX_RANGES: usize = 64;
const WAIT_MARGIN: f64 = 1.15;

pub struct DownloadPlan {
    segments: Vec<MseSegmentInfo>,
    total_ms: u64,
    stored: BTreeMap<u32, u64>,
    stored_bytes: u64,
    budget: u64,
    in_flight: VecDeque<u32>,
    playhead: u32,
    prefetch: bool,
    sampled_bytes: u64,
    sampled_ms: u64,
}

impl DownloadPlan {
    pub fn new(segments: Vec<MseSegmentInfo>, budget: u64) -> Result<Self, String> {
        if segments.is_empty() {
            return Err("O índice de busca do filme está vazio.".into());
        }
        let total_ms = segments
            .last()
            .map(|last| last.start_ms + u64::from(last.duration_ms))
            .unwrap_or(0)
            .max(1);
        Ok(Self {
            segments,
            total_ms,
            stored: BTreeMap::new(),
            stored_bytes: 0,
            budget: budget.max(MIN_BUDGET),
            in_flight: VecDeque::new(),
            playhead: 0,
            prefetch: true,
            sampled_bytes: 0,
            sampled_ms: 0,
        })
    }

    pub fn from_index(bytes: &[u8], budget: u64) -> Result<Self, String> {
        let segments =
            decode_mse_index(bytes).map_err(|_| "O índice de busca do filme é inválido.")?;
        Self::new(segments, budget)
    }

    pub fn len(&self) -> u32 {
        self.segments.len() as u32
    }

    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    pub fn playhead(&self) -> u32 {
        self.playhead
    }

    pub fn budget(&self) -> u64 {
        self.budget
    }

    pub fn stored_bytes(&self) -> u64 {
        self.stored_bytes
    }

    pub fn segment_at(&self, seconds: f64) -> u32 {
        let ms = (seconds.max(0.0) * 1000.0) as u64;
        let after = self.segments.partition_point(|s| s.start_ms <= ms);
        after.saturating_sub(1) as u32
    }

    pub fn set_prefetch(&mut self, enabled: bool) {
        self.prefetch = enabled;
    }

    pub fn set_playhead(&mut self, seconds: f64) {
        self.playhead = self.segment_at(seconds);
    }

    pub fn seek(&mut self, seconds: f64) -> bool {
        self.set_playhead(seconds);
        let target = self.playhead;
        if self.stored.contains_key(&target) || self.in_flight.is_empty() {
            return false;
        }
        if self.in_flight.iter().take(2).any(|s| *s == target) {
            return false;
        }
        self.in_flight.clear();
        true
    }

    pub fn next_requests(&mut self) -> Vec<u32> {
        let mut out = Vec::new();
        while self.in_flight.len() < MAX_IN_FLIGHT {
            let Some(segment) = self.candidate() else {
                break;
            };
            self.in_flight.push_back(segment);
            out.push(segment);
        }
        out
    }

    pub fn in_flight(&self) -> u32 {
        self.in_flight.len() as u32
    }

    pub fn is_in_flight(&self, segment: u32) -> bool {
        self.in_flight.contains(&segment)
    }

    pub fn is_stored(&self, segment: u32) -> bool {
        self.stored.contains_key(&segment)
    }

    pub fn received(&mut self, segment: u32, bytes: u64) -> Vec<u32> {
        if segment >= self.len() {
            return Vec::new();
        }
        self.in_flight.retain(|s| *s != segment);
        if let Some(previous) = self.stored.insert(segment, bytes) {
            self.stored_bytes -= previous;
        }
        self.stored_bytes += bytes;
        self.sampled_bytes += bytes;
        self.sampled_ms += self.duration_ms(segment);
        self.evict()
    }

    pub fn hydrate(&mut self, segment: u32, bytes: u64) -> Vec<u32> {
        if segment >= self.len() {
            return Vec::new();
        }
        self.in_flight.retain(|s| *s != segment);
        if let Some(previous) = self.stored.insert(segment, bytes) {
            self.stored_bytes -= previous;
        }
        self.stored_bytes += bytes;
        self.sampled_bytes += bytes;
        self.sampled_ms += self.duration_ms(segment);
        self.evict()
    }

    pub fn forget(&mut self, segment: u32) {
        if let Some(bytes) = self.stored.remove(&segment) {
            self.stored_bytes -= bytes;
        }
    }

    pub fn failed(&mut self, segment: u32) {
        self.in_flight.retain(|s| *s != segment);
    }

    pub fn cancel(&mut self) {
        self.in_flight.clear();
    }

    pub fn switch_track(&mut self) {
        self.stored.clear();
        self.stored_bytes = 0;
        self.in_flight.clear();
    }

    pub fn set_budget(&mut self, budget: u64) -> Vec<u32> {
        self.budget = budget.max(MIN_BUDGET);
        self.evict()
    }

    pub fn complete(&self) -> bool {
        self.stored.len() == self.segments.len()
    }

    pub fn wait_seconds(&self, position: f64, transfer_bps: u64) -> Option<f64> {
        let start = self.segment_at(position);
        let missing: Vec<u32> = (start..self.len())
            .filter(|s| !self.stored.contains_key(s))
            .collect();
        if missing.is_empty() {
            return Some(0.0);
        }
        if transfer_bps == 0 || self.sampled_ms == 0 {
            return None;
        }
        let bytes: u64 = missing.iter().filter_map(|s| self.estimate(*s)).sum();
        let bytes = bytes as f64 * WAIT_MARGIN;
        let remaining = (self.total_ms as f64 / 1000.0 - position.max(0.0)).max(0.0);
        let during_playback = transfer_bps as f64 / 8.0 * remaining;
        let stored_ahead: u64 = self.stored.range(start..).map(|(_, b)| b).sum();
        if stored_ahead as f64 + bytes - during_playback > self.budget as f64 {
            return Some(f64::INFINITY);
        }
        Some((bytes * 8.0 / transfer_bps as f64 - remaining).max(0.0))
    }

    pub fn progress(
        &self,
        total_bytes: u64,
        transfer_bps: u64,
        reconnecting: bool,
    ) -> StreamProgress {
        let stored_ms: u64 = self.stored.keys().map(|s| self.duration_ms(*s)).sum();
        let mut ahead_ms = 0;
        let mut index = self.playhead;
        while self.stored.contains_key(&index) {
            ahead_ms += self.duration_ms(index);
            index += 1;
        }
        let scale = |ms: u64| {
            ((u128::from(total_bytes) * u128::from(ms)) / u128::from(self.total_ms)) as u64
        };
        StreamProgress {
            cached_bytes: scale(stored_ms).min(total_bytes),
            total_bytes,
            transfer_bps,
            link_bps: None,
            buffered_ahead_bytes: scale(ahead_ms).min(total_bytes),
            reconnecting,
            complete: self.complete(),
            cached_ranges: self.ranges(),
        }
    }

    fn ranges(&self) -> Vec<(u16, u16)> {
        let mut out: Vec<(u16, u16)> = Vec::new();
        for segment in self.stored.keys() {
            let info = self.segments[*segment as usize];
            let end_ms = info.start_ms + u64::from(info.duration_ms);
            let start = (info.start_ms * RANGE_BUCKETS / self.total_ms).min(999) as u16;
            let end = (end_ms * RANGE_BUCKETS)
                .div_ceil(self.total_ms)
                .clamp(u64::from(start) + 1, RANGE_BUCKETS) as u16;
            let full = out.len() >= MAX_RANGES;
            if let Some(last) = out.last_mut()
                && (start <= last.1 || full)
            {
                last.1 = last.1.max(end);
            } else {
                out.push((start, end));
            }
        }
        out
    }

    fn duration_ms(&self, segment: u32) -> u64 {
        self.segments
            .get(segment as usize)
            .map_or(0, |s| u64::from(s.duration_ms))
    }

    fn estimate(&self, segment: u32) -> Option<u64> {
        if self.sampled_ms == 0 {
            return None;
        }
        let bytes = u128::from(self.sampled_bytes) * u128::from(self.duration_ms(segment))
            / u128::from(self.sampled_ms);
        Some((bytes as u64).max(1))
    }

    fn missing(&self, segment: u32) -> bool {
        !self.stored.contains_key(&segment) && !self.in_flight.contains(&segment)
    }

    fn need_end(&self) -> u32 {
        self.playhead.saturating_add(NEED_AHEAD).min(self.len())
    }

    fn evict_floor(&self) -> u32 {
        self.playhead.saturating_sub(KEEP_BEHIND)
    }

    fn pending_bytes(&self) -> u64 {
        self.in_flight
            .iter()
            .filter_map(|s| self.estimate(*s))
            .sum()
    }

    fn kept_bytes(&self) -> u64 {
        self.stored
            .range(self.evict_floor()..)
            .map(|(_, b)| b)
            .sum()
    }

    fn candidate(&self) -> Option<u32> {
        let need_end = self.need_end();
        if let Some(segment) = (self.playhead..need_end).find(|s| self.missing(*s)) {
            return Some(segment);
        }
        if !self.prefetch {
            return None;
        }
        let pending = self.pending_bytes();
        if let Some(segment) = (need_end..self.len()).find(|s| self.missing(*s)) {
            let cost = self.estimate(segment)?;
            let total = self
                .kept_bytes()
                .saturating_add(pending)
                .saturating_add(cost);
            return (total <= self.budget).then_some(segment);
        }
        let segment = (0..self.playhead).rev().find(|s| self.missing(*s))?;
        let cost = self.estimate(segment)?;
        let total = self
            .stored_bytes
            .saturating_add(pending)
            .saturating_add(cost);
        (total <= self.budget).then_some(segment)
    }

    fn evict(&mut self) -> Vec<u32> {
        let mut out = Vec::new();
        while self.stored_bytes > self.budget {
            let Some(victim) = self.eviction_candidate() else {
                break;
            };
            self.forget(victim);
            out.push(victim);
        }
        out
    }

    fn eviction_candidate(&self) -> Option<u32> {
        let floor = self.evict_floor();
        let need_end = self.need_end();
        if let Some(victim) = self
            .stored
            .range(..floor)
            .next()
            .map(|(segment, _)| *segment)
            .or_else(|| {
                self.stored
                    .range(need_end..)
                    .next_back()
                    .map(|(segment, _)| *segment)
            })
        {
            return Some(victim);
        }
        if self.stored.len() <= 2 {
            return None;
        }
        let keep = [self.playhead, self.playhead.saturating_add(1)];
        self.stored
            .keys()
            .copied()
            .filter(|segment| !keep.contains(segment))
            .max_by_key(|segment| segment.abs_diff(self.playhead))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sync2gether_core::datachannel::encode_mse_index;

    const SEGMENT: u64 = 1024 * 1024;

    fn index(count: u32) -> Vec<MseSegmentInfo> {
        (0..count)
            .map(|i| MseSegmentInfo {
                start_ms: u64::from(i) * 4000,
                duration_ms: 4000,
            })
            .collect()
    }

    fn deliver(plan: &mut DownloadPlan) -> Vec<u32> {
        let mut order = Vec::new();
        loop {
            let requests = plan.next_requests();
            if requests.is_empty() && plan.in_flight.is_empty() {
                return order;
            }
            for segment in plan.in_flight.clone() {
                plan.received(segment, SEGMENT);
                order.push(segment);
            }
        }
    }

    #[test]
    fn keeps_several_requests_in_flight_and_downloads_the_whole_movie() {
        let mut plan = DownloadPlan::new(index(20), u64::MAX).unwrap();
        assert_eq!(plan.next_requests(), vec![0, 1, 2]);
        assert!(plan.next_requests().is_empty());
        assert!(plan.is_in_flight(1));
        assert!(plan.received(0, SEGMENT).is_empty());
        assert_eq!(plan.next_requests(), vec![3]);
        for segment in [1, 2, 3] {
            plan.received(segment, SEGMENT);
        }
        let rest = deliver(&mut plan);
        assert_eq!(rest, (4..20).collect::<Vec<_>>());
        assert!(plan.complete());
        assert_eq!(plan.wait_seconds(0.0, 1), Some(0.0));
        let progress = plan.progress(5_000_000, 0, false);
        assert!(progress.complete && progress.valid());
        assert_eq!(progress.cached_bytes, 5_000_000);
        assert_eq!(progress.cached_ranges, vec![(0, 1000)]);
    }

    #[test]
    fn decodes_the_host_index() {
        let plan = DownloadPlan::from_index(&encode_mse_index(&index(5)), 0).unwrap();
        assert_eq!(plan.len(), 5);
        assert_eq!(plan.budget(), MIN_BUDGET);
        assert_eq!(plan.segment_at(0.0), 0);
        assert_eq!(plan.segment_at(7.999), 1);
        assert_eq!(plan.segment_at(8.0), 2);
        assert_eq!(plan.segment_at(500.0), 4);
        assert!(DownloadPlan::from_index(&[0, 0, 0, 0], 0).is_err());
        assert!(DownloadPlan::from_index(&[1, 2], 0).is_err());
    }

    #[test]
    fn seeking_far_cancels_and_restarts_at_the_new_position() {
        let mut plan = DownloadPlan::new(index(100), u64::MAX).unwrap();
        plan.next_requests();
        plan.received(0, SEGMENT);
        assert!(!plan.seek(1.0));
        assert!(plan.seek(200.0));
        assert_eq!(plan.next_requests(), vec![50, 51, 52]);
        assert!(!plan.seek(204.5), "segmento 51 já está a caminho");
        assert!(!plan.seek(2.0), "segmento 0 já está guardado");
        assert_eq!(plan.playhead(), 0);
    }

    #[test]
    fn after_the_end_it_fills_what_was_skipped_behind_the_playhead() {
        let mut plan = DownloadPlan::new(index(12), u64::MAX).unwrap();
        plan.seek(32.0);
        let order = deliver(&mut plan);
        assert_eq!(&order[..4], &[8, 9, 10, 11]);
        assert_eq!(&order[4..], &[7, 6, 5, 4, 3, 2, 1, 0]);
        assert!(plan.complete());
    }

    #[test]
    fn a_small_budget_keeps_what_is_ahead_and_drops_what_was_watched() {
        let budget = 70 * SEGMENT;
        let mut plan = DownloadPlan::new(index(200), budget).unwrap();
        deliver(&mut plan);
        assert!(plan.stored_bytes() <= budget);
        assert_eq!(plan.stored.len(), 70);
        assert!((0..70).all(|s| plan.is_stored(s)));

        plan.set_playhead(100.0 * 4.0);
        let mut evicted = Vec::new();
        loop {
            let requests = plan.next_requests();
            if requests.is_empty() {
                break;
            }
            for segment in requests {
                evicted.extend(plan.received(segment, SEGMENT));
            }
        }
        assert!(plan.stored_bytes() <= budget);
        assert!(evicted.iter().all(|s| *s < 98), "{evicted:?}");
        assert!((100..170).all(|s| plan.is_stored(s)));
    }

    #[test]
    fn the_segments_needed_now_are_fetched_even_without_room() {
        let mut plan = DownloadPlan::new(index(200), 0).unwrap();
        deliver(&mut plan);
        let full = plan.stored.len();
        assert_eq!(full as u64, MIN_BUDGET / SEGMENT);
        plan.set_playhead(150.0 * 4.0);
        let order = deliver(&mut plan);
        assert_eq!(&order[..8], &(150..158).collect::<Vec<_>>()[..]);
        assert!(plan.stored_bytes() <= MIN_BUDGET);
        assert!((150..158).all(|s| plan.is_stored(s)));
    }

    #[test]
    fn shrinking_the_budget_evicts_behind_first() {
        let mut plan = DownloadPlan::new(index(100), u64::MAX).unwrap();
        deliver(&mut plan);
        plan.set_playhead(50.0 * 4.0);
        let evicted = plan.set_budget(64 * SEGMENT);
        assert_eq!(evicted.len(), 36);
        assert_eq!(&evicted[..3], &[0, 1, 2]);
        assert!(evicted.iter().all(|s| *s < 48));
        assert!((48..100).all(|s| plan.is_stored(s)));
    }

    #[test]
    fn without_prefetch_it_only_keeps_the_next_segments() {
        let mut plan = DownloadPlan::new(index(100), u64::MAX).unwrap();
        plan.set_prefetch(false);
        assert_eq!(deliver(&mut plan), (0..NEED_AHEAD).collect::<Vec<_>>());
        plan.set_playhead(40.0);
        assert_eq!(deliver(&mut plan), (10..18).collect::<Vec<_>>());
    }

    #[test]
    fn switching_tracks_starts_over_from_the_playhead() {
        let mut plan = DownloadPlan::new(index(30), u64::MAX).unwrap();
        deliver(&mut plan);
        plan.set_playhead(40.0);
        plan.switch_track();
        assert_eq!(plan.stored_bytes(), 0);
        assert_eq!(plan.next_requests(), vec![10, 11, 12]);
    }

    #[test]
    fn estimates_how_long_to_wait_on_a_slow_link() {
        let mut plan = DownloadPlan::new(index(900), u64::MAX).unwrap();
        for segment in plan.next_requests() {
            plan.received(segment, 4_000_000);
        }
        assert_eq!(plan.wait_seconds(0.0, 0), None);
        let movie = 900.0 * 4.0;
        let fast = plan.wait_seconds(0.0, 16_000_000).unwrap();
        assert_eq!(fast, 0.0);
        let half = plan.wait_seconds(0.0, 4_000_000).unwrap();
        let expected = 897.0 * 4.0 * 2.0 * WAIT_MARGIN - movie;
        assert!((half - expected).abs() < 1.0, "{half} vs {expected}");
        plan.set_budget(500_000_000);
        assert_eq!(plan.wait_seconds(0.0, 4_000_000), Some(f64::INFINITY));
        assert_eq!(plan.wait_seconds(0.0, 16_000_000), Some(0.0));
        let progress = plan.progress(1_000_000_000, 4_000_000, false);
        assert!(progress.valid() && !progress.complete);
        assert_eq!(progress.cached_ranges, vec![(0, 4)]);
        assert_eq!(progress.buffered_ahead_bytes, progress.cached_bytes);
    }

    #[test]
    fn scattered_segments_past_the_range_limit_still_reach_the_end() {
        let mut plan = DownloadPlan::new(index(400), u64::MAX).unwrap();
        for segment in (0..399).step_by(6) {
            plan.received(segment, SEGMENT);
        }
        plan.received(399, SEGMENT);
        let ranges = plan.progress(1_000_000, 0, false).cached_ranges;
        assert_eq!(ranges.len(), MAX_RANGES);
        assert_eq!(ranges.last(), Some(&(945, 1000)));
        assert!(ranges.windows(2).all(|w| w[0].1 < w[1].0));
    }

    #[test]
    fn failed_and_forgotten_segments_are_requested_again() {
        let mut plan = DownloadPlan::new(index(10), u64::MAX).unwrap();
        assert_eq!(plan.next_requests(), vec![0, 1, 2]);
        plan.failed(1);
        plan.received(0, SEGMENT);
        assert_eq!(plan.next_requests(), vec![1, 3]);
        plan.forget(0);
        plan.cancel();
        assert_eq!(plan.next_requests(), vec![0, 1, 2]);
    }

    #[test]
    fn hydrated_segments_count_as_stored_and_are_not_downloaded_again() {
        assert_eq!(MIN_BUDGET, 32 * 1024 * 1024);
        let mut plan = DownloadPlan::new(index(20), u64::MAX).unwrap();
        assert!(plan.hydrate(0, SEGMENT).is_empty());
        assert!(plan.is_stored(0));
        assert_eq!(plan.stored_bytes(), SEGMENT);
        assert_eq!(plan.next_requests(), vec![1, 2, 3]);
        let wait = plan.wait_seconds(0.0, 8_000_000).unwrap();
        assert!(wait.is_finite());
        assert!(plan.hydrate(99, SEGMENT).is_empty());
        assert_eq!(plan.stored_bytes(), SEGMENT);
        assert!(!plan.complete());
    }

    #[test]
    fn a_huge_bitrate_stream_never_grows_past_the_kept_window() {
        let big = 20 * 1024 * 1024;
        let mut plan = DownloadPlan::new(index(20), 0).unwrap();
        for segment in plan.next_requests() {
            plan.received(segment, big);
        }
        assert_eq!(plan.stored.len(), 2);
        assert!(plan.is_stored(0));
        assert!(plan.is_stored(1));
        assert!(!plan.is_stored(2));
        assert!(plan.stored_bytes() <= plan.budget() + 2 * big);
    }
}
