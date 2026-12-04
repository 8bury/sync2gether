use serde::Serialize;
use std::collections::{HashSet, VecDeque};
use sync2gether_core::{
    chunks,
    datachannel::{self, Item, Request, decode_mse_index},
};

const MAX_QUEUE: usize = 64;
const PREPARED_AHEAD: usize = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ServerAction {
    ReadChunk {
        index: u32,
        offset: u64,
        length: u32,
    },
    RemuxIndex,
    RemuxInit {
        track: u8,
    },
    RemuxSegment {
        track: u8,
        segment: u32,
    },
}

pub struct StreamServer {
    file_size: u64,
    chunk_size: u32,
    chunk_count: u32,
    hash_table: Vec<u8>,
    remux_enabled: bool,
    queue: VecDeque<Item>,
    outgoing: VecDeque<VecDeque<Vec<u8>>>,
    in_flight: Option<Item>,
    unique_chunks: HashSet<u32>,
    unique_segments: HashSet<u32>,
    total_segments: u32,
    sent_bytes: u64,
}

impl StreamServer {
    pub fn new(file_size: u64, chunk_size: u32, hash_table: Vec<u8>, remux_enabled: bool) -> Self {
        let chunk_count = chunks::chunk_count(file_size, chunk_size) as u32;
        Self {
            file_size,
            chunk_size,
            chunk_count,
            hash_table,
            remux_enabled,
            queue: VecDeque::new(),
            outgoing: VecDeque::new(),
            in_flight: None,
            unique_chunks: HashSet::new(),
            unique_segments: HashSet::new(),
            total_segments: 0,
            sent_bytes: 0,
        }
    }

    pub fn on_request(&mut self, bytes: &[u8]) -> Result<(), String> {
        let request = Request::decode(bytes)
            .map_err(|_| "O convidado enviou um pedido de streaming inválido.".to_owned())?;
        match request {
            Request::Cancel => {
                self.queue.clear();
                self.outgoing.clear();
                self.in_flight = None;
                Ok(())
            }
            Request::HashTable => self.enqueue(Item::HashTable),
            Request::Chunk(index) => self.enqueue(Item::Chunk(index)),
            Request::MseIndex => self.enqueue(Item::MseIndex),
            Request::MseInit(track) => self.enqueue(Item::MseInit(track)),
            Request::MseSegment { track, segment } => {
                self.enqueue(Item::MseSegment { track, segment })
            }
        }
    }

    fn enqueue(&mut self, item: Item) -> Result<(), String> {
        if self.queue.len() >= MAX_QUEUE {
            return Err("Fila de pedidos de streaming cheia.".to_owned());
        }
        self.queue.push_back(item);
        Ok(())
    }

    pub fn next_action(&mut self) -> Option<ServerAction> {
        if self.outgoing.len() > PREPARED_AHEAD || self.in_flight.is_some() {
            return None;
        }
        let item = self.queue.pop_front()?;
        match item {
            Item::HashTable => {
                self.push_fragments(Item::HashTable, &self.hash_table.clone());
                None
            }
            Item::Chunk(index) => {
                if index >= self.chunk_count {
                    self.push_failure(item);
                    return None;
                }
                let offset = u64::from(index) * u64::from(self.chunk_size);
                let length = self
                    .file_size
                    .saturating_sub(offset)
                    .min(u64::from(self.chunk_size)) as u32;
                self.in_flight = Some(item);
                Some(ServerAction::ReadChunk {
                    index,
                    offset,
                    length,
                })
            }
            Item::MseIndex => {
                if !self.remux_enabled {
                    self.push_failure(item);
                    return None;
                }
                self.in_flight = Some(item);
                Some(ServerAction::RemuxIndex)
            }
            Item::MseInit(track) => {
                if !self.remux_enabled {
                    self.push_failure(item);
                    return None;
                }
                self.in_flight = Some(item);
                Some(ServerAction::RemuxInit { track })
            }
            Item::MseSegment { track, segment } => {
                if !self.remux_enabled {
                    self.push_failure(item);
                    return None;
                }
                self.in_flight = Some(item);
                Some(ServerAction::RemuxSegment { track, segment })
            }
        }
    }

    pub fn provide_chunk(&mut self, index: u32, data: &[u8]) {
        if self.in_flight != Some(Item::Chunk(index)) {
            return;
        }
        self.in_flight = None;
        self.unique_chunks.insert(index);
        self.sent_bytes += data.len() as u64;
        self.push_fragments(Item::Chunk(index), data);
    }

    pub fn fail_chunk(&mut self, index: u32) {
        if self.in_flight != Some(Item::Chunk(index)) {
            return;
        }
        self.in_flight = None;
        self.push_failure(Item::Chunk(index));
    }

    pub fn provide_mse_index(&mut self, data: &[u8]) {
        if self.in_flight != Some(Item::MseIndex) {
            return;
        }
        self.in_flight = None;
        self.sent_bytes += data.len() as u64;
        if let Ok(segments) = decode_mse_index(data) {
            self.total_segments = segments.len() as u32;
        }
        self.push_fragments(Item::MseIndex, data);
    }

    pub fn fail_mse_index(&mut self) {
        if self.in_flight != Some(Item::MseIndex) {
            return;
        }
        self.in_flight = None;
        self.push_failure(Item::MseIndex);
    }

    pub fn provide_mse_init(&mut self, track: u8, data: &[u8]) {
        if self.in_flight != Some(Item::MseInit(track)) {
            return;
        }
        self.in_flight = None;
        self.sent_bytes += data.len() as u64;
        self.push_fragments(Item::MseInit(track), data);
    }

    pub fn fail_mse_init(&mut self, track: u8) {
        if self.in_flight != Some(Item::MseInit(track)) {
            return;
        }
        self.in_flight = None;
        self.push_failure(Item::MseInit(track));
    }

    pub fn provide_mse_segment(&mut self, track: u8, segment: u32, data: &[u8]) {
        let item = Item::MseSegment { track, segment };
        if self.in_flight != Some(item) {
            return;
        }
        self.in_flight = None;
        self.unique_segments.insert(segment);
        self.sent_bytes += data.len() as u64;
        self.push_fragments(item, data);
    }

    pub fn fail_mse_segment(&mut self, track: u8, segment: u32) {
        let item = Item::MseSegment { track, segment };
        if self.in_flight != Some(item) {
            return;
        }
        self.in_flight = None;
        self.push_failure(item);
    }

    pub fn take_fragment(&mut self) -> Option<Vec<u8>> {
        let front = self.outgoing.front_mut()?;
        let fragment = front.pop_front();
        if front.is_empty() {
            self.outgoing.pop_front();
        }
        fragment
    }

    pub fn has_outgoing(&self) -> bool {
        !self.outgoing.is_empty()
    }

    pub fn sent_bytes(&self) -> u64 {
        self.sent_bytes
    }

    pub fn unique_chunks(&self) -> u32 {
        if self.remux_enabled {
            self.unique_segments.len() as u32
        } else {
            self.unique_chunks.len() as u32
        }
    }

    pub fn total_chunks(&self) -> u32 {
        if self.remux_enabled {
            self.total_segments
        } else {
            self.chunk_count
        }
    }

    fn push_fragments(&mut self, item: Item, payload: &[u8]) {
        self.outgoing
            .push_back(datachannel::fragments(item, payload).collect());
    }

    fn push_failure(&mut self, item: Item) {
        self.outgoing
            .push_back(VecDeque::from([datachannel::failure(item)]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sync2gether_core::datachannel::{MseSegmentInfo, encode_mse_index};

    const CHUNK: u32 = 256 * 1024;

    fn index(count: u32) -> Vec<u8> {
        let infos: Vec<MseSegmentInfo> = (0..count)
            .map(|i| MseSegmentInfo {
                start_ms: u64::from(i) * 4_000,
                duration_ms: 4_000,
            })
            .collect();
        encode_mse_index(&infos)
    }

    fn drain(server: &mut StreamServer) {
        while server.has_outgoing() {
            server.take_fragment();
        }
    }

    #[test]
    fn the_remux_path_reports_segments_instead_of_byte_chunks() {
        let mut server = StreamServer::new(u64::from(CHUNK) * 1_000, CHUNK, Vec::new(), true);
        server.on_request(&Request::MseIndex.encode()).unwrap();
        assert_eq!(server.next_action(), Some(ServerAction::RemuxIndex));
        server.provide_mse_index(&index(10));
        assert_eq!(server.total_chunks(), 10);
        drain(&mut server);

        server
            .on_request(
                &Request::MseSegment {
                    track: 0,
                    segment: 0,
                }
                .encode(),
            )
            .unwrap();
        assert_eq!(
            server.next_action(),
            Some(ServerAction::RemuxSegment {
                track: 0,
                segment: 0
            })
        );
        server.provide_mse_segment(0, 0, &[1, 2, 3]);
        drain(&mut server);

        server
            .on_request(
                &Request::MseSegment {
                    track: 7,
                    segment: 7,
                }
                .encode(),
            )
            .unwrap();
        assert_eq!(
            server.next_action(),
            Some(ServerAction::RemuxSegment {
                track: 7,
                segment: 7
            })
        );
        server.provide_mse_segment(7, 7, &[4, 5, 6]);

        assert_eq!(server.unique_chunks(), 2);
        assert_eq!(server.total_chunks(), 10);
    }
}
