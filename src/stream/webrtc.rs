use super::{
    ChunkIndex, StreamEvent, StreamPhase, StreamTelemetry, file_bitrate_bps, file_io,
    nat::{self, Happening, IceWatch, MAX_WINDOW},
    remux,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::File,
    io,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use str0m::{
    Input, Rtc,
    change::SdpOffer,
    channel::ChannelId,
    net::{Protocol, Receive},
};
use sync2gether_core::{
    datachannel::{self, Item, Request},
    protocol::{SubtitleTrackInfo, WebStreamMse},
};
use tokio::{net::UdpSocket, sync::mpsc, task::JoinHandle};

const OPEN_TIMEOUT: Duration = Duration::from_secs(20);
const MIN_WINDOW: usize = 256 * 1024;
const WINDOW_SECONDS: f64 = 0.75;
const WINDOW_SAMPLE: Duration = Duration::from_millis(100);
const RATE_DECAY: f64 = 0.97;
const TELEMETRY: Duration = Duration::from_millis(500);
const MAX_QUEUE: usize = 128;
const STALL_TIMEOUT: Duration = Duration::from_secs(20);
const IDLE_WAIT: Duration = Duration::from_millis(1);
const REMUX_UNAVAILABLE: &str = "Remux indisponível";
const READ_CANCELLED: &str = "Leitura cancelada";
const FILE_CHANGED: &str = "O arquivo mudou depois de aberto.";
const STALLED: &str = "A conexão direta com o navegador parou de responder.";

#[derive(Clone)]
pub struct CachedWebMedia {
    pub remux: Option<Arc<remux::RemuxSession>>,
    pub subtitles: Arc<remux::EmbeddedSubtitles>,
}

pub struct WebHost {
    rtc: Rtc,
    sockets: HashMap<SocketAddr, Arc<UdpSocket>>,
    channel: Option<ChannelId>,
    path: PathBuf,
    index: Arc<ChunkIndex>,
    duration: f64,
    remux: Option<Arc<remux::RemuxSession>>,
    subtitles: Arc<remux::EmbeddedSubtitles>,
}

impl Drop for WebHost {
    fn drop(&mut self) {
        nat::close_rtc_channel(&mut self.rtc, &self.sockets, self.channel.take());
    }
}

pub async fn prepare(
    offer: &str,
    path: PathBuf,
    index: Arc<ChunkIndex>,
    duration: f64,
    stun: bool,
    allow_loopback: bool,
) -> Result<(String, WebHost), String> {
    prepare_with_cache(offer, path, index, duration, stun, allow_loopback, None).await
}

pub async fn prepare_raw(
    offer: &str,
    path: PathBuf,
    index: Arc<ChunkIndex>,
    duration: f64,
    stun: bool,
    allow_loopback: bool,
) -> Result<(String, WebHost), String> {
    prepare_inner(
        offer,
        path,
        index,
        duration,
        stun,
        allow_loopback,
        false,
        None,
    )
    .await
}

pub async fn prepare_with_cache(
    offer: &str,
    path: PathBuf,
    index: Arc<ChunkIndex>,
    duration: f64,
    stun: bool,
    allow_loopback: bool,
    cached: Option<CachedWebMedia>,
) -> Result<(String, WebHost), String> {
    prepare_inner(
        offer,
        path,
        index,
        duration,
        stun,
        allow_loopback,
        true,
        cached,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn prepare_inner(
    offer: &str,
    path: PathBuf,
    index: Arc<ChunkIndex>,
    duration: f64,
    stun: bool,
    allow_loopback: bool,
    for_browser: bool,
    cached: Option<CachedWebMedia>,
) -> Result<(String, WebHost), String> {
    let offer =
        SdpOffer::from_sdp_string(offer).map_err(|_| "Oferta de streaming inválida.".to_owned())?;
    let probing = (for_browser && cached.is_none()).then(|| {
        let probe_path = path.clone();
        tokio::task::spawn_blocking(move || remux::RemuxSession::open_for_web(&probe_path))
    });
    let (rtc, sockets) = nat::bind_rtc(stun, allow_loopback).await?;
    let media = if !for_browser {
        CachedWebMedia {
            remux: None,
            subtitles: Arc::new(remux::EmbeddedSubtitles::empty()),
        }
    } else if let Some(media) = cached {
        media
    } else {
        let (remux, subtitles) = match probing {
            Some(task) => task
                .await
                .unwrap_or_else(|_| (None, remux::EmbeddedSubtitles::empty())),
            None => (None, remux::EmbeddedSubtitles::empty()),
        };
        CachedWebMedia {
            remux: remux.map(Arc::new),
            subtitles: Arc::new(subtitles),
        }
    };
    let mut host = WebHost {
        rtc,
        sockets,
        channel: None,
        path,
        index,
        duration,
        remux: media.remux.clone(),
        subtitles: media.subtitles.clone(),
    };
    let answer = host
        .rtc
        .sdp_api()
        .accept_offer(offer)
        .map_err(|_| crate::i18n::text().stream_errors.web_answer.to_owned())?;
    host.drain(&mut Vec::new())?;
    Ok((answer.to_sdp_string(), host))
}

#[derive(Debug, PartialEq, Eq)]
enum Incoming {
    Cancel,
    Accepted,
    Invalid,
}

struct Outgoing {
    pieces: VecDeque<Vec<u8>>,
}

struct Reading {
    item: Item,
    cancel: Arc<AtomicBool>,
    task: JoinHandle<io::Result<Vec<u8>>>,
}

impl WebHost {
    pub fn chunk_size(&self) -> u32 {
        self.index.chunk_size
    }
    pub fn digest(&self) -> &str {
        &self.index.digest
    }
    pub fn media_path(&self) -> &Path {
        &self.path
    }
    pub fn mse_info(&self) -> Option<WebStreamMse> {
        self.remux.as_ref().map(|r| r.probe().web_stream_mse())
    }
    pub fn subtitle_tracks(&self) -> Vec<SubtitleTrackInfo> {
        self.subtitles.tracks()
    }
    pub fn embedded_subtitles(&self) -> Arc<remux::EmbeddedSubtitles> {
        self.subtitles.clone()
    }
    pub fn cached_media(&self) -> CachedWebMedia {
        CachedWebMedia {
            remux: self.remux.clone(),
            subtitles: self.subtitles.clone(),
        }
    }

    fn drain(&mut self, happenings: &mut Vec<Happening>) -> Result<Instant, String> {
        nat::drain_rtc(&mut self.rtc, &self.sockets, happenings)
    }

    pub fn run(self, id: u64, events: mpsc::Sender<StreamEvent>) -> JoinHandle<()> {
        tokio::spawn(async move {
            let outcome = self.serve(id, &events).await;
            let _ = events
                .send(match outcome {
                    Ok(()) => StreamEvent::Ended { id },
                    Err(error) => StreamEvent::Failed { id, error },
                })
                .await;
        })
    }

    async fn serve(mut self, id: u64, events: &mpsc::Sender<StreamEvent>) -> Result<(), String> {
        let file = Arc::new(
            File::open(&self.path)
                .map_err(|_| crate::i18n::text().stream_errors.open_file.to_owned())?,
        );
        let length = file
            .metadata()
            .map_err(|_| crate::i18n::text().stream_errors.open_file.to_owned())?
            .len();
        if length != self.index.file_size {
            return Err(FILE_CHANGED.into());
        }
        let (mut packets, _readers) = nat::spawn_udp_readers(&self.sockets);
        let mut telemetry = Telemetry::new(&self.index, self.duration);
        let _ = events.try_send(StreamEvent::Telemetry {
            id,
            telemetry: telemetry.snapshot(StreamPhase::Connecting),
        });
        let started = Instant::now();
        let mut queue: VecDeque<Item> = VecDeque::new();
        let mut window = SendWindow::new(Instant::now());
        let mut current: Option<Outgoing> = None;
        let mut prepared: Option<Outgoing> = None;
        let mut reading: Option<Reading> = None;
        let mut happenings = Vec::new();
        let mut ice = IceWatch::default();
        let mut zero_timeouts: u32 = 0;
        let mut report = tokio::time::interval(TELEMETRY);
        report.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut deadline = self.drain(&mut happenings)?;
        loop {
            for happening in happenings.drain(..) {
                match happening {
                    Happening::Opened(opened) => self.channel = Some(opened),
                    Happening::Data(from, bytes) => {
                        if self.channel != Some(from) {
                            continue;
                        }
                        match incoming(&mut queue, reading.as_ref().map(|job| job.item), &bytes) {
                            Incoming::Cancel => {
                                queue.clear();
                                current = None;
                                prepared = None;
                                if let Some(job) = reading.take() {
                                    job.cancel.store(true, Ordering::Relaxed);
                                    job.task.abort();
                                }
                            }
                            Incoming::Accepted => {}
                            Incoming::Invalid => {
                                return Err("Pedido de streaming inválido.".into());
                            }
                        }
                    }
                    Happening::Closed(closed) => {
                        if self.channel == Some(closed) {
                            self.channel = None;
                            return Ok(());
                        }
                    }
                    Happening::PeerClosed => {
                        self.channel = None;
                        return Ok(());
                    }
                    Happening::Ice(state) => {
                        let was_interrupted = ice.interrupted();
                        ice.observe(state, Instant::now());
                        if was_interrupted && !ice.interrupted() {
                            window.reset_after_blip(Instant::now());
                        }
                    }
                }
            }
            if !self.rtc.is_alive() {
                return Err("A conexão direta de streaming caiu.".into());
            }
            if self.channel.is_none() && started.elapsed() > OPEN_TIMEOUT {
                return Err(
                    "O convidado não conseguiu se conectar diretamente a este computador.".into(),
                );
            }
            if let Some(open) = self.channel {
                deadline = self.send_pending(open, &mut current, &mut window, &mut happenings)?;
                if current.is_none()
                    && let Some(next) = prepared.take()
                {
                    current = Some(next);
                    continue;
                }
                if prepared.is_none() && reading.is_none() {
                    let immediate = match queue.pop_front() {
                        Some(Item::HashTable) => {
                            let table = self.index.serialize_hashes();
                            Some(datachannel::fragments(Item::HashTable, &table).collect())
                        }
                        Some(Item::MseIndex) => Some(match &self.remux {
                            Some(session) => {
                                let data = session.probe().encoded_index();
                                datachannel::fragments(Item::MseIndex, &data).collect()
                            }
                            None => VecDeque::from([datachannel::failure(Item::MseIndex)]),
                        }),
                        Some(Item::Chunk(index)) => {
                            reading = Some(self.read_chunk(&file, index));
                            None
                        }
                        Some(Item::MseInit(track)) => {
                            reading = Some(self.remux_init(track));
                            None
                        }
                        Some(Item::MseSegment { track, segment }) => {
                            reading = Some(self.remux_segment(track, segment));
                            None
                        }
                        None => None,
                    };
                    if let Some(pieces) = immediate {
                        let fresh = current.is_none();
                        queue_outgoing(&mut current, &mut prepared, Outgoing { pieces });
                        if fresh {
                            continue;
                        }
                    }
                }
            }
            let now = Instant::now();
            if ice.expired(now) {
                return Err("A conexão direta de streaming caiu.".into());
            }
            let mut wait = deadline.saturating_duration_since(now);
            if let Some(left) = ice.remaining(now) {
                wait = wait.min(left);
            }
            let backpressured = self.channel.is_some_and(|open| {
                current.is_some()
                    && self
                        .rtc
                        .channel(open)
                        .is_some_and(|mut handle| handle.buffered_amount() >= window.limit())
            });
            if backpressured && wait.is_zero() && zero_timeouts >= 4 {
                wait = IDLE_WAIT;
            }
            tokio::select! {
                packet = packets.recv() => {
                    zero_timeouts = 0;
                    let Some((local, source, bytes)) = packet else {
                        return Err("A conexão direta de streaming falhou.".into());
                    };
                    if self.channel.is_some() {
                        telemetry.peer_addr = Some(source);
                    }
                    if let Ok(receive) = Receive::new(Protocol::Udp, source, local, &bytes) {
                        self.rtc
                            .handle_input(Input::Receive(Instant::now(), receive))
                            .map_err(|_| "A conexão direta de streaming falhou.".to_owned())?;
                    }
                    deadline = self.drain(&mut happenings)?;
                }
                _ = tokio::time::sleep(wait) => {
                    let prev_deadline = deadline;
                    self.rtc
                        .handle_input(Input::Timeout(Instant::now()))
                        .map_err(|_| "A conexão direta de streaming falhou.".to_owned())?;
                    deadline = self.drain(&mut happenings)?;
                    if happenings.is_empty() && deadline <= prev_deadline {
                        zero_timeouts = zero_timeouts.saturating_add(1);
                    } else {
                        zero_timeouts = 0;
                    }
                }
                done = async { (&mut reading.as_mut().unwrap().task).await }, if reading.is_some() => {
                    zero_timeouts = 0;
                    if let Some(job) = reading.take() {
                        let pieces = match done {
                            Ok(Ok(data)) => {
                                match job.item {
                                    Item::Chunk(index) => telemetry.sent_chunk(index),
                                    Item::MseSegment { segment, .. } => {
                                        telemetry.sent_segment(segment, data.len() as u64);
                                    }
                                    _ => telemetry.sent_bytes(data.len() as u64),
                                }
                                datachannel::fragments(job.item, &data).collect()
                            }
                            Ok(Err(_)) | Err(_) => VecDeque::from([datachannel::failure(job.item)]),
                        };
                        queue_outgoing(&mut current, &mut prepared, Outgoing { pieces });
                    }
                }
                _ = report.tick() => {
                    let phase = if self.channel.is_some() { StreamPhase::Streaming } else { StreamPhase::Connecting };
                    match events.try_send(StreamEvent::Telemetry { id, telemetry: telemetry.snapshot(phase) }) {
                        Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => {}
                        Err(mpsc::error::TrySendError::Closed(_)) => return Ok(()),
                    }
                }
            }
        }
    }

    fn read_chunk(&self, file: &Arc<File>, index: u32) -> Reading {
        let file = file.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let token = cancel.clone();
        let chunks = &self.index;
        let valid = (index as usize) < chunks.hashes.len();
        let chunk_size = u64::from(chunks.chunk_size);
        let offset = u64::from(index) * chunk_size;
        let len = chunks.file_size.saturating_sub(offset).min(chunk_size) as usize;
        let task = tokio::task::spawn_blocking(move || {
            if !valid {
                return Err(io::Error::other(
                    crate::i18n::text().stream_errors.chunk_out_of_file,
                ));
            }
            if token.load(Ordering::Relaxed) {
                return Err(io::Error::other(READ_CANCELLED));
            }
            let mut buffer = vec![0; len];
            file_io::read_exact_at(&file, &mut buffer, offset).map(|()| buffer)
        });
        Reading {
            item: Item::Chunk(index),
            cancel,
            task,
        }
    }

    fn remux_init(&self, track: u8) -> Reading {
        let remux = self.remux.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let token = cancel.clone();
        let task = tokio::task::spawn_blocking(move || {
            let Some(session) = remux else {
                return Err(io::Error::other(REMUX_UNAVAILABLE));
            };
            if token.load(Ordering::Relaxed) {
                return Err(io::Error::other(READ_CANCELLED));
            }
            session.init_segment(track).map_err(io::Error::other)
        });
        Reading {
            item: Item::MseInit(track),
            cancel,
            task,
        }
    }

    fn remux_segment(&self, track: u8, segment: u32) -> Reading {
        let remux = self.remux.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let token = cancel.clone();
        let task = tokio::task::spawn_blocking(move || {
            let Some(session) = remux else {
                return Err(io::Error::other(REMUX_UNAVAILABLE));
            };
            if token.load(Ordering::Relaxed) {
                return Err(io::Error::other(READ_CANCELLED));
            }
            session
                .media_segment_cancellable(track, segment, &token)
                .map_err(io::Error::other)
        });
        Reading {
            item: Item::MseSegment { track, segment },
            cancel,
            task,
        }
    }

    fn send_pending(
        &mut self,
        open: ChannelId,
        current: &mut Option<Outgoing>,
        window: &mut SendWindow,
        happenings: &mut Vec<Happening>,
    ) -> Result<Instant, String> {
        if let Some(mut handle) = self.rtc.channel(open) {
            window.sample(handle.buffered_amount(), Instant::now());
        }
        while let Some(outgoing) = current.as_mut() {
            let Some(piece) = outgoing.pieces.front() else {
                *current = None;
                break;
            };
            let Some(mut handle) = self.rtc.channel(open) else {
                break;
            };
            if handle.buffered_amount() >= window.limit() {
                if window.stalled(Instant::now()) {
                    return Err(STALLED.into());
                }
                break;
            }
            let accepted = handle
                .write(true, piece)
                .map_err(|_| "A conexão de streaming com o navegador falhou.".to_owned())?;
            self.drain(happenings)?;
            if !accepted {
                break;
            }
            if let Some(piece) = outgoing.pieces.pop_front() {
                window.wrote(piece.len());
            }
        }
        if current.is_none() {
            window.resumed();
        }
        self.drain(happenings)
    }
}

struct SendWindow {
    written: u64,
    acked: u64,
    last_acked: u64,
    blocked_since: Option<Instant>,
    at: Instant,
    rate: f64,
}

impl SendWindow {
    fn new(now: Instant) -> Self {
        Self {
            written: 0,
            acked: 0,
            last_acked: 0,
            blocked_since: None,
            at: now,
            rate: 0.0,
        }
    }

    fn wrote(&mut self, bytes: usize) {
        self.written += bytes as u64;
    }

    fn acked(&self) -> u64 {
        self.acked
    }

    fn sample(&mut self, buffered: usize, now: Instant) {
        let elapsed = now.duration_since(self.at);
        if elapsed < WINDOW_SAMPLE {
            return;
        }
        let acked = self.written.saturating_sub(buffered as u64);
        let rate = acked.saturating_sub(self.acked) as f64 / elapsed.as_secs_f64();
        self.rate = rate.max(self.rate * RATE_DECAY);
        self.acked = acked;
        self.at = now;
    }

    fn limit(&self) -> usize {
        ((self.rate * WINDOW_SECONDS) as usize)
            .saturating_add(MIN_WINDOW)
            .min(MAX_WINDOW)
    }

    fn stalled(&mut self, now: Instant) -> bool {
        if self.acked() != self.last_acked {
            self.last_acked = self.acked();
            self.blocked_since = None;
        }
        let since = *self.blocked_since.get_or_insert(now);
        now.duration_since(since) >= STALL_TIMEOUT
    }

    fn resumed(&mut self) {
        self.blocked_since = None;
        self.last_acked = self.acked();
    }

    fn reset_after_blip(&mut self, now: Instant) {
        self.blocked_since = None;
        self.last_acked = self.acked();
        self.at = now;
    }
}

fn queue_outgoing(
    current: &mut Option<Outgoing>,
    prepared: &mut Option<Outgoing>,
    outgoing: Outgoing,
) {
    if current.is_none() {
        *current = Some(outgoing);
    } else {
        *prepared = Some(outgoing);
    }
}

fn requested_item(request: Request) -> Option<Item> {
    match request {
        Request::HashTable => Some(Item::HashTable),
        Request::Chunk(index) => Some(Item::Chunk(index)),
        Request::MseIndex => Some(Item::MseIndex),
        Request::MseInit(track) => Some(Item::MseInit(track)),
        Request::MseSegment { track, segment } => Some(Item::MseSegment { track, segment }),
        Request::Cancel => None,
    }
}

fn control_item(item: Item) -> bool {
    matches!(item, Item::HashTable | Item::MseIndex | Item::MseInit(_))
}

fn incoming(queue: &mut VecDeque<Item>, reading: Option<Item>, bytes: &[u8]) -> Incoming {
    let Ok(request) = Request::decode(bytes) else {
        return Incoming::Invalid;
    };
    let Some(item) = requested_item(request) else {
        return Incoming::Cancel;
    };
    if reading == Some(item) || queue.contains(&item) {
        return Incoming::Accepted;
    }
    if queue.len() >= MAX_QUEUE {
        return Incoming::Invalid;
    }
    if control_item(item) {
        queue.push_front(item);
    } else {
        queue.push_back(item);
    }
    Incoming::Accepted
}

struct Telemetry {
    chunk_size: u64,
    total_bytes: u64,
    chunks_total: u64,
    bitrate: Option<u64>,
    peer_addr: Option<SocketAddr>,
    unique: HashSet<u32>,
    sent: u64,
    sent_segment_bytes: u64,
    previous: (u64, Instant),
}
impl Telemetry {
    fn new(index: &ChunkIndex, duration: f64) -> Self {
        Self {
            chunk_size: u64::from(index.chunk_size),
            total_bytes: index.file_size,
            chunks_total: index.hashes.len() as u64,
            bitrate: file_bitrate_bps(index.file_size, duration),
            peer_addr: None,
            unique: HashSet::new(),
            sent: 0,
            sent_segment_bytes: 0,
            previous: (0, Instant::now()),
        }
    }
    fn sent_chunk(&mut self, index: u32) {
        self.unique.insert(index);
        self.sent += self.chunk_size;
    }
    fn sent_segment(&mut self, index: u32, bytes: u64) {
        self.unique.insert(index);
        self.sent += bytes;
        self.sent_segment_bytes += bytes;
    }
    fn sent_bytes(&mut self, bytes: u64) {
        self.sent += bytes;
    }
    fn snapshot(&mut self, phase: StreamPhase) -> StreamTelemetry {
        let now = Instant::now();
        let elapsed = now.duration_since(self.previous.1).as_secs_f64().max(0.001);
        let bps = ((self.sent.saturating_sub(self.previous.0)) as f64 * 8.0 / elapsed) as u64;
        self.previous = (self.sent, now);
        let unique = self.unique.len() as u64;
        let chunks = unique.saturating_mul(self.chunk_size).min(self.total_bytes);
        let cached = if self.sent_segment_bytes > 0 {
            self.sent_segment_bytes
        } else {
            chunks
        };
        StreamTelemetry {
            active: true,
            is_sender: true,
            phase,
            peer_addr: self.peer_addr,
            file_bitrate_bps: self.bitrate,
            transfer_bps: bps,
            cached_bytes: cached.min(self.total_bytes),
            total_bytes: self.total_bytes,
            chunks_cached: unique.min(self.chunks_total),
            chunks_total: self.chunks_total,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_send_window_follows_the_measured_rate() {
        let start = Instant::now();
        let mut window = SendWindow::new(start);
        assert_eq!(window.limit(), MIN_WINDOW);

        window.wrote(4 * 1024 * 1024);
        window.sample(
            4 * 1024 * 1024 - 1_000_000,
            start + Duration::from_millis(50),
        );
        assert_eq!(
            window.limit(),
            MIN_WINDOW,
            "amostras curtas demais são ignoradas"
        );
        window.sample(
            4 * 1024 * 1024 - 1_000_000,
            start + Duration::from_millis(500),
        );
        let expected = (2_000_000.0 * WINDOW_SECONDS) as usize + MIN_WINDOW;
        assert_eq!(window.limit(), expected);

        let mut at = start + Duration::from_millis(500);
        for _ in 0..10 {
            at += Duration::from_millis(200);
            window.sample(4 * 1024 * 1024 - 1_000_000, at);
        }
        assert!(
            window.limit() < expected,
            "a janela encolhe quando nada é confirmado"
        );
        assert!(window.limit() > MIN_WINDOW, "mas encolhe devagar");

        window.wrote(1 << 30);
        window.sample(0, at + Duration::from_secs(1));
        assert_eq!(window.limit(), MAX_WINDOW);
    }

    #[test]
    fn a_blocked_data_channel_fails_once_nothing_is_acknowledged() {
        let start = Instant::now();
        let mut window = SendWindow::new(start);
        window.wrote(4 * 1024 * 1024);
        window.sample(4 * 1024 * 1024, start + Duration::from_secs(1));
        assert!(!window.stalled(start + Duration::from_secs(1)));
        assert!(
            !window
                .stalled(start + Duration::from_secs(1) + STALL_TIMEOUT - Duration::from_secs(1))
        );
        assert!(window.stalled(start + Duration::from_secs(1) + STALL_TIMEOUT));

        window.wrote(1024);
        window.sample(4 * 1024 * 1024 - 1_000_000, start + Duration::from_secs(30));
        assert!(
            !window.stalled(start + Duration::from_secs(30)),
            "um ack novo reinicia a espera"
        );
        assert!(window.stalled(start + Duration::from_secs(30) + STALL_TIMEOUT));

        window.resumed();
        assert!(!window.stalled(start + Duration::from_secs(90)));
    }

    #[test]
    fn an_overflowing_queue_fails_instead_of_stalling_the_browser() {
        let mut queue: VecDeque<Item> = VecDeque::new();
        for index in 0..MAX_QUEUE as u32 {
            assert_eq!(
                incoming(&mut queue, None, &Request::Chunk(index).encode()),
                Incoming::Accepted
            );
        }
        assert_eq!(
            incoming(&mut queue, None, &Request::Chunk(u32::MAX).encode()),
            Incoming::Invalid
        );
        assert_eq!(queue.len(), MAX_QUEUE);
        assert!(matches!(queue.back(), Some(Item::Chunk(index)) if *index == 127));

        let mut empty: VecDeque<Item> = VecDeque::new();
        assert_eq!(incoming(&mut empty, None, &[0xff, 0xff]), Incoming::Invalid);
        assert!(empty.is_empty());
        assert_eq!(
            incoming(
                &mut empty,
                None,
                &Request::MseSegment {
                    track: 2,
                    segment: 9
                }
                .encode()
            ),
            Incoming::Accepted
        );
        assert_eq!(
            empty.front(),
            Some(&Item::MseSegment {
                track: 2,
                segment: 9
            })
        );
        assert_eq!(
            incoming(&mut empty, None, &Request::Cancel.encode()),
            Incoming::Cancel
        );
    }

    #[test]
    fn control_requests_jump_ahead_of_queued_segments() {
        let mut queue: VecDeque<Item> = VecDeque::new();
        for index in 0..4u32 {
            assert_eq!(
                incoming(&mut queue, None, &Request::Chunk(index).encode()),
                Incoming::Accepted
            );
        }
        assert_eq!(
            incoming(&mut queue, None, &Request::MseInit(1).encode()),
            Incoming::Accepted
        );
        assert_eq!(queue.front(), Some(&Item::MseInit(1)));
        assert_eq!(
            incoming(&mut queue, None, &Request::MseIndex.encode()),
            Incoming::Accepted
        );
        assert_eq!(queue.front(), Some(&Item::MseIndex));
        assert_eq!(
            incoming(&mut queue, None, &Request::HashTable.encode()),
            Incoming::Accepted
        );
        assert_eq!(queue.front(), Some(&Item::HashTable));
        assert_eq!(queue.len(), 7);
        assert!(matches!(queue.back(), Some(Item::Chunk(index)) if *index == 3));
    }

    #[test]
    fn repeated_requests_for_the_same_item_are_answered_once() {
        let mut queue: VecDeque<Item> = VecDeque::new();
        assert_eq!(
            incoming(&mut queue, None, &Request::Chunk(5).encode()),
            Incoming::Accepted
        );
        assert_eq!(
            incoming(&mut queue, None, &Request::Chunk(5).encode()),
            Incoming::Accepted
        );
        assert_eq!(queue.len(), 1);
        assert_eq!(
            incoming(
                &mut queue,
                Some(Item::MseSegment {
                    track: 0,
                    segment: 7
                }),
                &Request::MseSegment {
                    track: 0,
                    segment: 7
                }
                .encode()
            ),
            Incoming::Accepted
        );
        assert_eq!(
            queue.len(),
            1,
            "o item em leitura não entra na fila de novo"
        );
        assert_eq!(
            incoming(&mut queue, None, &Request::MseIndex.encode()),
            Incoming::Accepted
        );
        assert_eq!(
            incoming(&mut queue, None, &Request::MseIndex.encode()),
            Incoming::Accepted
        );
        assert_eq!(queue.len(), 2);
    }

    #[test]
    fn resetting_the_send_window_after_an_ice_blip_preserves_byte_counters() {
        let start = Instant::now();
        let mut window = SendWindow::new(start);
        window.wrote(2_000_000);
        window.sample(500_000, start + Duration::from_millis(500));
        assert_eq!(window.acked(), 1_500_000);
        assert!(!window.stalled(start + Duration::from_secs(1)));
        window.reset_after_blip(start + Duration::from_secs(3));
        window.sample(400_000, start + Duration::from_secs(4));
        assert_eq!(window.acked(), 1_600_000);
        assert!(!window.stalled(start + Duration::from_secs(4)));
    }
}
