use std::collections::{HashMap, HashSet, VecDeque};
use sync2gether_core::{
    chunks,
    datachannel::{self, Assembly, Fragment, Item, Request},
    protocol::StreamProgress,
};

pub const MAX_IN_FLIGHT: usize = 3;
pub const READ_WINDOW: u64 = 2 * 1024 * 1024;
pub const MAX_CHUNK_RETRIES: u8 = 3;
pub const MAX_TABLE_RETRIES: u8 = 3;
pub const CORRUPTED: &str = "Os dados recebidos do anfitrião estão corrompidos.";
const RANGE_BUCKETS: u64 = 1000;
const MAX_RANGES: usize = 64;

pub struct StreamClient {
    file_size: u64,
    chunk_size: u32,
    count: u32,
    digest: String,
    hashes: Option<Vec<[u8; 32]>>,
    raw_hash_table: Option<Vec<u8>>,
    assembly: Option<Assembly>,
    cache: HashMap<u32, Vec<u8>>,
    order: VecDeque<u32>,
    budget: usize,
    ahead: u32,
    in_flight: VecDeque<u32>,
    needed: VecDeque<u32>,
    seen: HashSet<u32>,
    disk_cached: HashSet<u32>,
    newly_verified: Vec<u32>,
    failures: HashMap<u32, u8>,
    table_failures: u8,
    playhead: u32,
    outgoing: Vec<Vec<u8>>,
    received: u64,
    error: Option<String>,
}

impl StreamClient {
    pub fn new(file_size: u64, chunk_size: u32, digest: &str, budget_bytes: u64) -> Self {
        let chunk_size = chunk_size.max(1);
        let count = chunks::chunk_count(file_size, chunk_size) as u32;
        let budget = (budget_bytes / u64::from(chunk_size)).max(8) as usize;
        Self {
            file_size,
            chunk_size,
            count,
            digest: digest.to_owned(),
            hashes: None,
            raw_hash_table: None,
            assembly: None,
            cache: HashMap::new(),
            order: VecDeque::new(),
            budget,
            ahead: (budget as u32 / 2).max(4),
            in_flight: VecDeque::new(),
            needed: VecDeque::new(),
            seen: HashSet::new(),
            disk_cached: HashSet::new(),
            newly_verified: Vec::new(),
            failures: HashMap::new(),
            table_failures: 0,
            playhead: 0,
            outgoing: vec![Request::HashTable.encode()],
            received: 0,
            error: None,
        }
    }

    pub fn ready(&self) -> bool {
        self.hashes.is_some()
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    pub fn file_size(&self) -> u64 {
        self.file_size
    }
    pub fn received_bytes(&self) -> u64 {
        self.received
    }
    pub fn take_requests(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.outgoing)
    }

    pub fn hash_table_bytes(&self) -> Option<&[u8]> {
        self.raw_hash_table.as_deref()
    }

    pub fn set_hash_table(&mut self, table: &[u8]) -> bool {
        let Ok(hashes) = chunks::verify_table(table, &self.digest, self.file_size, self.chunk_size)
        else {
            return false;
        };
        self.hashes = Some(hashes);
        self.raw_hash_table = Some(table.to_vec());
        let pending = Request::HashTable.encode();
        self.outgoing.retain(|request| *request != pending);
        self.schedule();
        true
    }

    pub fn mark_disk_cached(&mut self, indices: &[u32]) {
        for index in indices {
            if *index >= self.count {
                continue;
            }
            self.disk_cached.insert(*index);
            self.seen.insert(*index);
            self.in_flight.retain(|i| i != index);
            self.needed.retain(|i| i != index);
            if self
                .assembly
                .as_ref()
                .is_some_and(|a| a.item() == Item::Chunk(*index))
            {
                self.assembly = None;
            }
        }
        self.schedule();
    }

    pub fn is_disk_cached(&self, index: u32) -> bool {
        self.disk_cached.contains(&index)
    }

    pub fn unmark_disk_cached(&mut self, index: u32) {
        if self.disk_cached.remove(&index) && !self.cache.contains_key(&index) {
            self.need(index);
        }
    }

    pub fn get_chunk(&self, index: u32) -> Option<&[u8]> {
        self.cache.get(&index).map(Vec::as_slice)
    }

    pub fn take_verified_indices(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.newly_verified)
    }

    pub fn in_flight_indices(&self) -> Vec<u32> {
        self.in_flight.iter().copied().collect()
    }

    pub fn fail_in_flight(&mut self, index: u32) {
        self.in_flight.retain(|i| *i != index);
        if self
            .assembly
            .as_ref()
            .is_some_and(|a| a.item() == Item::Chunk(index))
        {
            self.assembly = None;
        }
        self.need(index);
    }

    pub fn hydrate_chunk(&mut self, index: u32, data: Vec<u8>) -> bool {
        if index >= self.count || data.len() != self.chunk_len(index) {
            return false;
        }
        if let Some(hashes) = &self.hashes
            && hashes
                .get(index as usize)
                .is_none_or(|hash| !chunks::chunk_matches(hash, &data))
        {
            return false;
        }
        self.in_flight.retain(|i| *i != index);
        if self
            .assembly
            .as_ref()
            .is_some_and(|a| a.item() == Item::Chunk(index))
        {
            self.assembly = None;
        }
        self.store_hydrated(index, data);
        self.schedule();
        true
    }

    pub fn missing_disk_chunk(&self, start: u64, end_inclusive: u64) -> Option<u32> {
        if start >= self.file_size || self.count == 0 {
            return None;
        }
        let chunk_size = u64::from(self.chunk_size);
        let end = end_inclusive
            .saturating_add(1)
            .min(self.file_size)
            .max(start + 1);
        let first = (start / chunk_size) as u32;
        let last = ((end - 1) / chunk_size).min(u64::from(self.count - 1)) as u32;
        (first..=last)
            .find(|index| self.disk_cached.contains(index) && !self.cache.contains_key(index))
    }

    pub fn reset_transport(&mut self) {
        self.assembly = None;
        self.in_flight.clear();
        self.outgoing.clear();
        if self.hashes.is_none() {
            self.outgoing.push(Request::HashTable.encode());
        }
        self.schedule();
    }

    pub fn on_message(&mut self, bytes: &[u8]) {
        let Ok(fragment) = datachannel::decode(bytes) else {
            self.error = Some("O anfitrião enviou dados de streaming inválidos.".into());
            return;
        };
        match fragment.item {
            Item::HashTable => self.table_fragment(&fragment),
            Item::Chunk(index) => self.chunk_fragment(index, &fragment),
            Item::MseIndex | Item::MseInit(_) | Item::MseSegment { .. } => {}
        }
    }

    fn table_fragment(&mut self, fragment: &Fragment<'_>) {
        if self.hashes.is_some() {
            return;
        }
        if !fragment.ok {
            self.error = Some("O anfitrião não enviou a tabela de blocos.".into());
            return;
        }
        let max = self.count as usize * 32;
        if fragment.offset == 0
            || self
                .assembly
                .as_ref()
                .is_none_or(|a| a.item() != Item::HashTable)
        {
            self.assembly = Some(Assembly::new(Item::HashTable));
        }
        let Some(assembly) = &mut self.assembly else {
            return;
        };
        match assembly.push(fragment, max) {
            Ok(Some(table)) => {
                self.assembly = None;
                if !self.set_hash_table(&table) {
                    self.error = Some("A tabela de blocos não confere com a do anfitrião.".into());
                }
            }
            Ok(None) => {}
            Err(_) => {
                self.assembly = None;
                self.retry_hash_table();
            }
        }
    }

    fn retry_hash_table(&mut self) {
        self.table_failures = self.table_failures.saturating_add(1);
        if self.table_failures >= MAX_TABLE_RETRIES {
            self.error = Some("A tabela de blocos não confere com a do anfitrião.".into());
            return;
        }
        self.outgoing.push(Request::HashTable.encode());
    }

    fn chunk_fragment(&mut self, index: u32, fragment: &Fragment<'_>) {
        if !self.in_flight.contains(&index) {
            return;
        }
        if !fragment.ok {
            self.in_flight.retain(|i| *i != index);
            self.error = Some("O anfitrião não conseguiu ler um trecho do filme.".into());
            return;
        }
        if fragment.offset == 0
            || self
                .assembly
                .as_ref()
                .is_none_or(|a| a.item() != Item::Chunk(index))
        {
            if fragment.offset != 0 {
                return;
            }
            self.assembly = Some(Assembly::new(Item::Chunk(index)));
        }
        let max = self.chunk_len(index);
        let Some(assembly) = &mut self.assembly else {
            return;
        };
        match assembly.push(fragment, max) {
            Ok(Some(data)) => {
                self.assembly = None;
                self.in_flight.retain(|i| *i != index);
                self.received += data.len() as u64;
                let valid = data.len() == max
                    && self
                        .hashes
                        .as_ref()
                        .and_then(|h| h.get(index as usize))
                        .is_some_and(|hash| chunks::chunk_matches(hash, &data));
                if valid {
                    self.failures.remove(&index);
                    self.store(index, data);
                } else {
                    self.retry_chunk(index);
                }
                self.schedule();
            }
            Ok(None) => {}
            Err(_) => {
                self.assembly = None;
                self.retry_chunk(index);
                self.schedule();
            }
        }
    }

    fn retry_chunk(&mut self, index: u32) {
        self.in_flight.retain(|i| *i != index);
        let failures = self.failures.entry(index).or_default();
        *failures = failures.saturating_add(1);
        if *failures >= MAX_CHUNK_RETRIES {
            self.error = Some(CORRUPTED.into());
            return;
        }
        self.need(index);
    }

    fn chunk_len(&self, index: u32) -> usize {
        let start = u64::from(index) * u64::from(self.chunk_size);
        self.file_size
            .saturating_sub(start)
            .min(u64::from(self.chunk_size)) as usize
    }

    fn store(&mut self, index: u32, data: Vec<u8>) {
        if !self.newly_verified.contains(&index) {
            self.newly_verified.push(index);
        }
        self.store_hydrated(index, data);
    }

    fn store_hydrated(&mut self, index: u32, data: Vec<u8>) {
        self.seen.insert(index);
        self.needed.retain(|i| *i != index);
        self.cache.insert(index, data);
        self.touch(index);
        while self.cache.len() > self.budget {
            let keep_from = self.playhead.saturating_sub(2);
            let keep_to = self.playhead.saturating_add(self.ahead);
            let Some(position) = self
                .order
                .iter()
                .position(|i| *i < keep_from || *i > keep_to)
            else {
                break;
            };
            if let Some(evicted) = self.order.remove(position) {
                self.cache.remove(&evicted);
            }
        }
    }

    fn touch(&mut self, index: u32) {
        self.order.retain(|i| *i != index);
        self.order.push_back(index);
    }

    pub fn read(&mut self, start: u64, end_inclusive: u64) -> Option<Vec<u8>> {
        if start >= self.file_size {
            return Some(Vec::new());
        }
        let end = end_inclusive
            .saturating_add(1)
            .min(self.file_size)
            .min(start + READ_WINDOW);
        let chunk_size = u64::from(self.chunk_size);
        let first = (start / chunk_size) as u32;
        let last = ((end.max(start + 1) - 1) / chunk_size) as u32;
        let probe_at_end = first == last && first + 2 >= self.count;
        if !probe_at_end {
            self.playhead = first;
        }
        if !self.cache.contains_key(&first) {
            if !self.disk_cached.contains(&first) {
                self.need(first);
            }
            return None;
        }
        let mut out = Vec::with_capacity((end - start) as usize);
        for index in first..=last {
            let Some(data) = self.cache.get(&index) else {
                break;
            };
            let chunk_start = u64::from(index) * chunk_size;
            let from = start.saturating_sub(chunk_start) as usize;
            let to = (end - chunk_start).min(data.len() as u64) as usize;
            out.extend_from_slice(&data[from..to]);
            self.touch(index);
        }
        self.schedule();
        Some(out)
    }

    fn need(&mut self, index: u32) {
        if !self.needed.contains(&index) {
            self.needed.push_front(index);
        }
        let useful = |i: &u32| *i >= index && *i <= index.saturating_add(MAX_IN_FLIGHT as u32);
        if !self.in_flight.is_empty() && !self.in_flight.iter().any(useful) {
            self.outgoing.push(Request::Cancel.encode());
            self.in_flight.clear();
            self.assembly = None;
        }
        self.schedule();
    }

    fn wanted(&self, index: u32) -> bool {
        !self.cache.contains_key(&index)
            && !self.disk_cached.contains(&index)
            && !self.in_flight.contains(&index)
            && self
                .failures
                .get(&index)
                .is_none_or(|failures| *failures < MAX_CHUNK_RETRIES)
    }

    fn schedule(&mut self) {
        if self.hashes.is_none() {
            return;
        }
        while self.in_flight.len() < MAX_IN_FLIGHT {
            let next = self
                .needed
                .iter()
                .copied()
                .find(|index| self.wanted(*index))
                .or_else(|| {
                    (self.playhead..self.playhead.saturating_add(self.ahead).min(self.count))
                        .find(|index| self.wanted(*index))
                });
            let Some(index) = next else {
                break;
            };
            self.needed.retain(|i| *i != index);
            self.in_flight.push_back(index);
            self.outgoing.push(Request::Chunk(index).encode());
        }
    }

    pub fn progress(&self, transfer_bps: u64, reconnecting: bool) -> StreamProgress {
        let chunk_size = u64::from(self.chunk_size);
        let mut cached_bytes = 0u64;
        let mut ahead = 0u64;
        let mut index = self.playhead;
        while index < self.count {
            if let Some(data) = self.cache.get(&index) {
                ahead += data.len() as u64;
            } else if self.disk_cached.contains(&index) {
                ahead += self.chunk_len(index) as u64;
            } else {
                break;
            }
            index += 1;
        }
        let mut cached: Vec<u32> = self
            .cache
            .keys()
            .chain(self.disk_cached.iter())
            .copied()
            .collect();
        cached.sort_unstable();
        cached.dedup();
        for index in &cached {
            let length = self
                .cache
                .get(index)
                .map_or_else(|| self.chunk_len(*index) as u64, |data| data.len() as u64);
            cached_bytes += length;
        }
        let mut ranges: Vec<(u16, u16)> = Vec::new();
        for index in cached {
            let start = u64::from(index) * chunk_size * RANGE_BUCKETS / self.file_size.max(1);
            let end = ((u64::from(index) + 1) * chunk_size).min(self.file_size) * RANGE_BUCKETS
                / self.file_size.max(1);
            let (start, end) = (start as u16, (end as u16).max(start as u16 + 1).min(1000));
            let full = ranges.len() >= MAX_RANGES;
            if let Some(last) = ranges.last_mut()
                && (start <= last.1 || full)
            {
                last.1 = last.1.max(end);
            } else {
                ranges.push((start, end));
            }
        }
        StreamProgress {
            cached_bytes: cached_bytes.min(self.file_size),
            total_bytes: self.file_size,
            transfer_bps,
            link_bps: None,
            buffered_ahead_bytes: ahead.min(self.file_size),
            reconnecting,
            complete: self.count > 0 && self.seen.len() >= self.count as usize,
            cached_ranges: ranges,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sync2gether_core::chunks::Identifier;

    const CHUNK: u32 = 4096;

    fn host(data: &[u8]) -> (Vec<[u8; 32]>, String) {
        let mut id = Identifier::new(CHUNK);
        id.update(data);
        let (_, hashes) = id.finish();
        let digest = chunks::table_digest(&hashes);
        (hashes, digest)
    }

    fn serve(client: &mut StreamClient, data: &[u8], hashes: &[[u8; 32]], corrupt: Option<u32>) {
        for request in client.take_requests() {
            match Request::decode(&request).unwrap() {
                Request::HashTable => {
                    let table = hashes.concat();
                    for piece in datachannel::fragments(Item::HashTable, &table) {
                        client.on_message(&piece);
                    }
                }
                Request::Chunk(index) => {
                    let start = index as usize * CHUNK as usize;
                    let end = (start + CHUNK as usize).min(data.len());
                    let mut chunk = data[start..end].to_vec();
                    if corrupt == Some(index) {
                        chunk[0] ^= 1;
                    }
                    for piece in datachannel::fragments(Item::Chunk(index), &chunk) {
                        client.on_message(&piece);
                    }
                }
                Request::Cancel
                | Request::MseIndex
                | Request::MseInit(_)
                | Request::MseSegment { .. } => {}
            }
        }
    }

    #[test]
    fn reads_wait_for_verified_chunks_and_return_exact_ranges() {
        let data: Vec<u8> = (0..(CHUNK as usize * 20 + 100))
            .map(|n| (n * 13 % 255) as u8)
            .collect();
        let (hashes, digest) = host(&data);
        let mut client = StreamClient::new(data.len() as u64, CHUNK, &digest, 64 * 1024);
        assert_eq!(client.read(0, 99), None);
        for _ in 0..10 {
            serve(&mut client, &data, &hashes, None);
        }
        assert!(client.ready());
        assert_eq!(client.read(0, 99).unwrap(), data[..100]);
        let start = CHUNK as u64 * 19 + 50;
        let mut got = None;
        for _ in 0..10 {
            got = client.read(start, data.len() as u64 + 10);
            if got.is_some() {
                break;
            }
            serve(&mut client, &data, &hashes, None);
        }
        assert_eq!(got.unwrap(), data[start as usize..]);
        assert!(client.cache.len() <= client.budget);
        let progress = client.progress(0, false);
        assert!(progress.valid());
        assert_eq!(progress.total_bytes, data.len() as u64);
        assert!(client.error().is_none());
    }

    #[test]
    fn corrupted_chunks_are_dropped_and_far_seeks_cancel_prefetch() {
        let data: Vec<u8> = (0..(CHUNK as usize * 40))
            .map(|n| (n % 241) as u8)
            .collect();
        let (hashes, digest) = host(&data);
        let mut client = StreamClient::new(data.len() as u64, CHUNK, &digest, 16 * CHUNK as u64);
        serve(&mut client, &data, &hashes, None);
        assert!(client.ready());
        assert_eq!(client.read(0, 10), None);
        serve(&mut client, &data, &hashes, Some(0));
        assert!(!client.cache.contains_key(&0));
        let mut first = None;
        for _ in 0..5 {
            first = client.read(0, 10);
            if first.is_some() {
                break;
            }
            serve(&mut client, &data, &hashes, None);
        }
        assert_eq!(first.unwrap(), data[..11]);
        let far = CHUNK as u64 * 35;
        assert_eq!(client.read(far, far + 10), None);
        let requests: Vec<Request> = client
            .take_requests()
            .iter()
            .map(|r| Request::decode(r).unwrap())
            .collect();
        let cancel = requests.iter().position(|r| *r == Request::Cancel).unwrap();
        assert_eq!(
            requests[cancel..]
                .iter()
                .find(|r| matches!(r, Request::Chunk(_))),
            Some(&Request::Chunk(35))
        );
    }

    #[test]
    fn scattered_chunks_past_the_range_limit_still_reach_the_end() {
        let file_size = u64::from(CHUNK) * 200;
        let mut client = StreamClient::new(file_size, CHUNK, &"0".repeat(64), 1 << 20);
        for index in (0..199).step_by(3) {
            client.cache.insert(index, vec![0u8; CHUNK as usize]);
        }
        client.cache.insert(199, vec![0u8; CHUNK as usize]);
        let ranges = client.progress(0, false).cached_ranges;
        assert_eq!(ranges.len(), MAX_RANGES);
        assert_eq!(ranges.last(), Some(&(945, 1000)));
        assert!(ranges.windows(2).all(|w| w[0].1 < w[1].0));
    }

    #[test]
    fn a_wrong_hash_table_is_reported() {
        let data = vec![7u8; CHUNK as usize * 2];
        let (hashes, _) = host(&data);
        let mut client = StreamClient::new(data.len() as u64, CHUNK, &"0".repeat(64), 1 << 20);
        serve(&mut client, &data, &hashes, None);
        assert!(!client.ready());
        assert!(client.error().is_some());
    }

    #[test]
    fn a_chunk_that_never_matches_the_hash_stops_with_a_clear_error() {
        let data: Vec<u8> = (0..(CHUNK as usize * 4)).map(|n| (n % 251) as u8).collect();
        let (hashes, digest) = host(&data);
        let mut client = StreamClient::new(data.len() as u64, CHUNK, &digest, 16 * CHUNK as u64);
        for _ in 0..8 {
            serve(&mut client, &data, &hashes, Some(0));
        }
        assert!(client.get_chunk(0).is_none());
        assert_eq!(client.error(), Some(CORRUPTED));
        let requests: Vec<Request> = client
            .take_requests()
            .iter()
            .map(|request| Request::decode(request).unwrap())
            .collect();
        assert!(!requests.contains(&Request::Chunk(0)), "{requests:?}");
    }

    #[test]
    fn a_broken_table_transfer_is_requested_again_and_then_given_up() {
        let mut client = StreamClient::new(1 << 20, CHUNK, &"0".repeat(64), 1 << 20);
        let table = vec![0u8; 40_000];
        let pieces: Vec<Vec<u8>> = datachannel::fragments(Item::HashTable, &table).collect();
        assert!(pieces.len() > 1);
        for attempt in 1..=MAX_TABLE_RETRIES {
            client.on_message(&pieces[1]);
            let requests: Vec<Request> = client
                .take_requests()
                .iter()
                .map(|request| Request::decode(request).unwrap())
                .collect();
            if attempt < MAX_TABLE_RETRIES {
                assert!(requests.contains(&Request::HashTable), "{requests:?}");
                assert!(client.error().is_none());
            } else {
                assert!(client.error().is_some());
            }
        }
    }

    #[test]
    fn a_zero_chunk_size_does_not_panic() {
        let mut client = StreamClient::new(4096, 0, &"0".repeat(64), 0);
        assert_eq!(client.read(0, 10), None);
        assert!(client.progress(0, false).valid());
    }

    #[test]
    fn a_probe_at_the_end_keeps_the_playback_window() {
        let data: Vec<u8> = (0..(CHUNK as usize * 20))
            .map(|n| (n % 239) as u8)
            .collect();
        let (hashes, digest) = host(&data);
        let mut client = StreamClient::new(data.len() as u64, CHUNK, &digest, 16 * CHUNK as u64);
        for _ in 0..10 {
            serve(&mut client, &data, &hashes, None);
        }
        assert!(client.read(0, 10).is_some());
        let ahead = client.progress(0, false).buffered_ahead_bytes;
        assert!(ahead > 0);
        let end = data.len() as u64 - 4;
        assert_eq!(client.read(end, end + 10), None);
        assert_eq!(client.playhead, 0);
        assert_eq!(client.progress(0, false).buffered_ahead_bytes, ahead);

        let middle = CHUNK as u64 * 5;
        client.read(middle, middle + 10);
        assert_eq!(client.playhead, 5);
    }

    #[test]
    fn chunks_already_saved_to_disk_are_not_downloaded_again() {
        let data: Vec<u8> = (0..(CHUNK as usize * 20 + 7))
            .map(|n| (n % 233) as u8)
            .collect();
        let (hashes, digest) = host(&data);
        let table = hashes.concat();
        let mut client = StreamClient::new(data.len() as u64, CHUNK, &digest, 8 * CHUNK as u64);
        assert!(!client.ready());
        assert!(client.set_hash_table(&table));
        assert!(client.ready());
        assert_eq!(client.hash_table_bytes(), Some(table.as_slice()));
        let requests = client.take_requests();
        assert!(
            !requests
                .iter()
                .any(|request| Request::decode(request).unwrap() == Request::HashTable)
        );

        client.mark_disk_cached(&[0, 1, 2, 999]);
        assert!(client.is_disk_cached(2));
        assert!(!client.is_disk_cached(999));
        let requests: Vec<Request> = client
            .take_requests()
            .iter()
            .map(|request| Request::decode(request).unwrap())
            .collect();
        assert!(!requests.contains(&Request::Chunk(0)), "{requests:?}");
        assert!(requests.contains(&Request::Chunk(3)), "{requests:?}");

        assert_eq!(client.read(0, 10), None);
        let requests: Vec<Request> = client
            .take_requests()
            .iter()
            .map(|request| Request::decode(request).unwrap())
            .collect();
        assert!(!requests.contains(&Request::Chunk(0)), "{requests:?}");

        assert_eq!(client.missing_disk_chunk(0, 10), Some(0));
        assert!(client.hydrate_chunk(0, data[..CHUNK as usize].to_vec()));
        assert!(!client.hydrate_chunk(0, vec![0u8; CHUNK as usize]));
        assert!(client.get_chunk(0).is_some());
        assert_eq!(client.missing_disk_chunk(0, 10), None);
        let second = u64::from(CHUNK) + 10;
        assert_eq!(client.missing_disk_chunk(u64::from(CHUNK), second), Some(1));
        assert_eq!(client.read(0, 10).unwrap(), data[..11]);
        assert!(client.take_verified_indices().is_empty());
    }

    #[test]
    fn verified_chunks_and_in_flight_are_reported_to_the_page() {
        let data: Vec<u8> = (0..(CHUNK as usize * 20))
            .map(|n| (n % 227) as u8)
            .collect();
        let (hashes, digest) = host(&data);
        let mut client = StreamClient::new(data.len() as u64, CHUNK, &digest, 16 * CHUNK as u64);
        serve(&mut client, &data, &hashes, None);
        serve(&mut client, &data, &hashes, None);
        let verified = client.take_verified_indices();
        assert!(verified.contains(&0), "{verified:?}");
        assert!(client.take_verified_indices().is_empty());
        let in_flight = client.in_flight_indices();
        assert!(!in_flight.is_empty());
        client.take_requests();
        let index = in_flight[0];
        client.fail_in_flight(index);
        let requests: Vec<Request> = client
            .take_requests()
            .iter()
            .map(|request| Request::decode(request).unwrap())
            .collect();
        assert!(requests.contains(&Request::Chunk(index)), "{requests:?}");
    }

    #[test]
    fn a_fully_cached_stream_reports_complete() {
        let data = vec![3u8; CHUNK as usize * 4];
        let (hashes, digest) = host(&data);
        let mut client = StreamClient::new(data.len() as u64, CHUNK, &digest, 16 * CHUNK as u64);
        assert!(client.set_hash_table(&hashes.concat()));
        assert!(!client.progress(0, false).complete);
        client.mark_disk_cached(&[0, 1, 2, 3]);
        let progress = client.progress(0, false);
        assert!(progress.complete, "{progress:?}");
        assert_eq!(progress.cached_bytes, data.len() as u64);
        assert_eq!(progress.cached_ranges, vec![(0, 1000)]);
    }

    #[test]
    fn unmarking_a_missing_disk_chunk_requests_it_from_the_network() {
        let data = vec![5u8; CHUNK as usize * 4];
        let (hashes, digest) = host(&data);
        let mut client = StreamClient::new(data.len() as u64, CHUNK, &digest, 16 * CHUNK as u64);
        assert!(client.set_hash_table(&hashes.concat()));
        client.mark_disk_cached(&[0, 1, 2, 3]);
        client.take_requests();
        assert_eq!(client.read(0, 10), None);
        assert!(client.take_requests().is_empty());
        client.unmark_disk_cached(0);
        assert!(!client.is_disk_cached(0));
        let requests: Vec<Request> = client
            .take_requests()
            .iter()
            .map(|request| Request::decode(request).unwrap())
            .collect();
        assert!(requests.contains(&Request::Chunk(0)), "{requests:?}");
    }
}
