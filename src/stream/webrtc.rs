use super::{
    ChunkIndex, StreamEvent, StreamPhase, StreamTelemetry, file_bitrate_bps, file_io, nat, remux,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::File,
    io,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use str0m::{
    Candidate, Event, IceConnectionState, Input, Output, Rtc,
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
const MAX_WINDOW: usize = 8 * 1024 * 1024;
const WINDOW_SECONDS: f64 = 0.75;
const WINDOW_SAMPLE: Duration = Duration::from_millis(100);
const RATE_DECAY: f64 = 0.97;
const TELEMETRY: Duration = Duration::from_millis(500);
const MAX_QUEUE: usize = 64;
const ICE_GRACE: Duration = Duration::from_secs(10);

pub struct WebHost {
    rtc: Rtc,
    sockets: HashMap<SocketAddr, Arc<UdpSocket>>,
    path: PathBuf,
    index: Arc<ChunkIndex>,
    duration: f64,
    remux: Option<Arc<remux::RemuxSession>>,
    subtitles: Arc<remux::EmbeddedSubtitles>,
}

fn local_addresses(allow_loopback: bool) -> Vec<IpAddr> {
    let mut out: Vec<IpAddr> = if_addrs::get_if_addrs()
        .map(|interfaces| {
            interfaces
                .into_iter()
                .map(|iface| iface.ip())
                .filter(|ip| ip.is_ipv4() && !ip.is_loopback() && !ip.is_unspecified())
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out.dedup();
    out.truncate(nat::MAX_CANDIDATES);
    if allow_loopback || out.is_empty() {
        out.push(IpAddr::from([127, 0, 0, 1]));
    }
    out
}

pub async fn prepare(
    offer: &str,
    path: PathBuf,
    index: Arc<ChunkIndex>,
    duration: f64,
    stun: bool,
    allow_loopback: bool,
) -> Result<(String, WebHost), String> {
    let offer = SdpOffer::from_sdp_string(offer)
        .map_err(|_| "O navegador enviou uma oferta de streaming inválida.".to_owned())?;
    let mut bound = Vec::new();
    for ip in local_addresses(allow_loopback) {
        let Ok(socket) = std::net::UdpSocket::bind(SocketAddr::new(ip, 0)) else {
            continue;
        };
        if socket.set_nonblocking(true).is_err() {
            continue;
        }
        let Ok(local) = socket.local_addr() else {
            continue;
        };
        let reflexive = if stun && !ip.is_loopback() {
            nat::stun_discover(&socket, nat::DEFAULT_STUN_SERVERS).await
        } else {
            None
        };
        bound.push((socket, local, reflexive));
    }
    if bound.is_empty() {
        return Err(crate::i18n::text().stream_errors.no_udp_port.into());
    }
    let probe_path = path.clone();
    let (remux, subtitles) =
        tokio::task::spawn_blocking(move || remux::RemuxSession::open_for_web(&probe_path))
            .await
            .unwrap_or_else(|_| (None, remux::EmbeddedSubtitles::empty()));
    let remux = remux.map(Arc::new);
    let subtitles = Arc::new(subtitles);
    let mut host = WebHost {
        rtc: Rtc::builder()
            .set_sctp_max_buffered_amount(MAX_WINDOW)
            .build(Instant::now()),
        sockets: HashMap::new(),
        path,
        index,
        duration,
        remux,
        subtitles,
    };
    for (socket, local, reflexive) in bound {
        let socket = UdpSocket::from_std(socket).map_err(|e| e.to_string())?;
        host.sockets.insert(local, Arc::new(socket));
        if let Ok(candidate) = Candidate::host(local, "udp") {
            host.rtc.add_local_candidate(candidate);
            host.drain(&mut Vec::new())?;
        }
        if let Some(mapped) = reflexive.filter(|mapped| *mapped != local && mapped.is_ipv4())
            && let Ok(candidate) = Candidate::server_reflexive(mapped, local, "udp")
        {
            host.rtc.add_local_candidate(candidate);
            host.drain(&mut Vec::new())?;
        }
    }
    let answer = host
        .rtc
        .sdp_api()
        .accept_offer(offer)
        .map_err(|_| crate::i18n::text().stream_errors.web_answer.to_owned())?;
    host.drain(&mut Vec::new())?;
    Ok((answer.to_sdp_string(), host))
}

enum Happening {
    Opened(ChannelId),
    Data(Vec<u8>),
    Closed,
    Ice(IceConnectionState),
}

#[derive(Debug, PartialEq, Eq)]
enum Incoming {
    Cancel,
    Accepted,
    Ignored,
    Invalid,
}

#[derive(Default)]
struct IceWatch {
    interrupted: Option<Instant>,
}

impl IceWatch {
    fn observe(&mut self, state: IceConnectionState, now: Instant) {
        match state {
            IceConnectionState::Disconnected => {
                self.interrupted.get_or_insert(now);
            }
            IceConnectionState::Checking
            | IceConnectionState::Connected
            | IceConnectionState::Completed => self.interrupted = None,
            _ => {}
        }
    }

    fn remaining(&self, now: Instant) -> Option<Duration> {
        self.interrupted
            .map(|at| ICE_GRACE.saturating_sub(now.duration_since(at)))
    }

    fn expired(&self, now: Instant) -> bool {
        self.remaining(now) == Some(Duration::ZERO)
    }
}

struct Outgoing {
    pieces: VecDeque<Vec<u8>>,
}

impl WebHost {
    pub fn chunk_size(&self) -> u32 {
        self.index.chunk_size
    }
    pub fn digest(&self) -> &str {
        &self.index.digest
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

    fn drain(&mut self, happenings: &mut Vec<Happening>) -> Result<Instant, String> {
        loop {
            match self.rtc.poll_output() {
                Ok(Output::Timeout(at)) => return Ok(at),
                Ok(Output::Transmit(transmit)) => {
                    if let Some(socket) = self.sockets.get(&transmit.source) {
                        let _ = socket.try_send_to(&transmit.contents, transmit.destination);
                    }
                }
                Ok(Output::Event(event)) => match event {
                    Event::ChannelOpen(id, label) if label == datachannel::LABEL => {
                        happenings.push(Happening::Opened(id))
                    }
                    Event::ChannelData(data) if data.binary => {
                        happenings.push(Happening::Data(data.data))
                    }
                    Event::ChannelClose(_) => happenings.push(Happening::Closed),
                    Event::IceConnectionStateChange(state) => {
                        happenings.push(Happening::Ice(state))
                    }
                    _ => {}
                },
                Err(_) => return Err("A conexão de streaming com o navegador falhou.".into()),
            }
        }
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
        let (packets_tx, mut packets) = mpsc::channel::<(SocketAddr, SocketAddr, Vec<u8>)>(256);
        let mut readers = Vec::new();
        for (local, socket) in &self.sockets {
            let (local, socket, tx) = (*local, socket.clone(), packets_tx.clone());
            readers.push(tokio::spawn(async move {
                let mut buffer = vec![0; 2048];
                while let Ok((n, source)) = socket.recv_from(&mut buffer).await {
                    if tx
                        .send((local, source, buffer[..n].to_vec()))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        }
        let _readers = AbortOnDrop(readers);
        let mut telemetry = Telemetry::new(&self.index, self.duration);
        let _ = events
            .send(StreamEvent::Telemetry {
                id,
                telemetry: telemetry.snapshot(StreamPhase::Connecting),
            })
            .await;
        let started = Instant::now();
        let mut channel: Option<ChannelId> = None;
        let mut queue: VecDeque<Item> = VecDeque::new();
        let mut window = SendWindow::new(Instant::now());
        let mut current: Option<Outgoing> = None;
        let mut prepared: Option<Outgoing> = None;
        let mut reading: Option<JoinHandle<(Item, io::Result<Vec<u8>>)>> = None;
        let mut happenings = Vec::new();
        let mut ice = IceWatch::default();
        let mut report = tokio::time::interval(TELEMETRY);
        report.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut deadline = self.drain(&mut happenings)?;
        loop {
            for happening in happenings.drain(..) {
                match happening {
                    Happening::Opened(opened) => channel = Some(opened),
                    Happening::Data(bytes) => match incoming(&mut queue, &bytes) {
                        Incoming::Cancel => {
                            queue.clear();
                            current = None;
                            prepared = None;
                            if let Some(task) = reading.take() {
                                task.abort();
                            }
                        }
                        Incoming::Accepted | Incoming::Ignored => {}
                        Incoming::Invalid => {
                            return Err(
                                "O navegador enviou um pedido de streaming inválido.".into()
                            );
                        }
                    },
                    Happening::Closed => return Ok(()),
                    Happening::Ice(state) => ice.observe(state, Instant::now()),
                }
            }
            if channel.is_none() && started.elapsed() > OPEN_TIMEOUT {
                return Err(
                    "O navegador não conseguiu se conectar diretamente a este computador.".into(),
                );
            }
            if let Some(open) = channel {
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
                return Err("A conexão direta com o navegador caiu.".into());
            }
            let mut wait = deadline.saturating_duration_since(now);
            if let Some(left) = ice.remaining(now) {
                wait = wait.min(left);
            }
            tokio::select! {
                packet = packets.recv() => {
                    let Some((local, source, bytes)) = packet else {
                        return Err("A conexão de streaming com o navegador falhou.".into());
                    };
                    if let Ok(receive) = Receive::new(Protocol::Udp, source, local, &bytes) {
                        self.rtc
                            .handle_input(Input::Receive(Instant::now(), receive))
                            .map_err(|_| "A conexão de streaming com o navegador falhou.".to_owned())?;
                    }
                    deadline = self.drain(&mut happenings)?;
                }
                _ = tokio::time::sleep(wait) => {
                    self.rtc
                        .handle_input(Input::Timeout(Instant::now()))
                        .map_err(|_| "A conexão de streaming com o navegador falhou.".to_owned())?;
                    deadline = self.drain(&mut happenings)?;
                }
                done = async { reading.as_mut().unwrap().await }, if reading.is_some() => {
                    reading = None;
                    let pieces = match done {
                        Ok((item, Ok(data))) => {
                            match item {
                                Item::Chunk(index) => telemetry.sent_chunk(index),
                                Item::MseSegment { segment, .. } => {
                                    telemetry.sent_segment(segment, data.len() as u64);
                                }
                                _ => telemetry.sent_bytes(data.len() as u64),
                            }
                            datachannel::fragments(item, &data).collect()
                        }
                        Ok((item, Err(_))) => VecDeque::from([datachannel::failure(item)]),
                        Err(_) => VecDeque::new(),
                    };
                    queue_outgoing(&mut current, &mut prepared, Outgoing { pieces });
                }
                _ = report.tick() => {
                    let phase = if channel.is_some() { StreamPhase::Streaming } else { StreamPhase::Connecting };
                    if events.send(StreamEvent::Telemetry { id, telemetry: telemetry.snapshot(phase) }).await.is_err() {
                        return Ok(());
                    }
                }
            }
            if !self.rtc.is_alive() {
                return Err("A conexão direta com o navegador caiu.".into());
            }
        }
    }

    fn read_chunk(&self, file: &Arc<File>, index: u32) -> JoinHandle<(Item, io::Result<Vec<u8>>)> {
        let file = file.clone();
        let chunks = &self.index;
        let valid = (index as usize) < chunks.hashes.len();
        let chunk_size = u64::from(chunks.chunk_size);
        let offset = u64::from(index) * chunk_size;
        let len = chunks.file_size.saturating_sub(offset).min(chunk_size) as usize;
        tokio::task::spawn_blocking(move || {
            if !valid {
                return (
                    Item::Chunk(index),
                    Err(io::Error::other(
                        crate::i18n::text().stream_errors.chunk_out_of_file,
                    )),
                );
            }
            let mut buffer = vec![0; len];
            let result = file_io::read_exact_at(&file, &mut buffer, offset).map(|()| buffer);
            (Item::Chunk(index), result)
        })
    }

    fn remux_init(&self, track: u8) -> JoinHandle<(Item, io::Result<Vec<u8>>)> {
        let remux = self.remux.clone();
        tokio::task::spawn_blocking(move || {
            let item = Item::MseInit(track);
            let Some(session) = remux else {
                return (item, Err(io::Error::other("Remux indisponível")));
            };
            (item, session.init_segment(track).map_err(io::Error::other))
        })
    }

    fn remux_segment(&self, track: u8, segment: u32) -> JoinHandle<(Item, io::Result<Vec<u8>>)> {
        let remux = self.remux.clone();
        tokio::task::spawn_blocking(move || {
            let item = Item::MseSegment { track, segment };
            let Some(session) = remux else {
                return (item, Err(io::Error::other("Remux indisponível")));
            };
            (
                item,
                session
                    .media_segment(track, segment)
                    .map_err(io::Error::other),
            )
        })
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
        self.drain(happenings)
    }
}

struct SendWindow {
    written: u64,
    acked: u64,
    at: Instant,
    rate: f64,
}

impl SendWindow {
    fn new(now: Instant) -> Self {
        Self {
            written: 0,
            acked: 0,
            at: now,
            rate: 0.0,
        }
    }

    fn wrote(&mut self, bytes: usize) {
        self.written += bytes as u64;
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

fn incoming(queue: &mut VecDeque<Item>, bytes: &[u8]) -> Incoming {
    let Ok(request) = Request::decode(bytes) else {
        return Incoming::Invalid;
    };
    let Some(item) = requested_item(request) else {
        return Incoming::Cancel;
    };
    if queue.len() >= MAX_QUEUE {
        return Incoming::Ignored;
    }
    queue.push_back(item);
    Incoming::Accepted
}

struct AbortOnDrop(Vec<JoinHandle<()>>);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        for task in &self.0 {
            task.abort();
        }
    }
}

struct Telemetry {
    chunk_size: u64,
    total_bytes: u64,
    chunks_total: u64,
    bitrate: Option<u64>,
    unique: HashSet<u32>,
    sent: u64,
    previous: (u64, Instant),
}
impl Telemetry {
    fn new(index: &ChunkIndex, duration: f64) -> Self {
        Self {
            chunk_size: u64::from(index.chunk_size),
            total_bytes: index.file_size,
            chunks_total: index.hashes.len() as u64,
            bitrate: file_bitrate_bps(index.file_size, duration),
            unique: HashSet::new(),
            sent: 0,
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
        StreamTelemetry {
            active: true,
            is_sender: true,
            phase,
            file_bitrate_bps: self.bitrate,
            transfer_bps: bps,
            cached_bytes: unique.saturating_mul(self.chunk_size).min(self.total_bytes),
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
    fn a_short_ice_blip_does_not_end_the_stream() {
        let start = Instant::now();
        let mut ice = IceWatch::default();
        assert!(!ice.expired(start));
        assert_eq!(ice.remaining(start), None);

        ice.observe(IceConnectionState::Disconnected, start);
        assert!(!ice.expired(start + Duration::from_secs(1)));
        assert_eq!(
            ice.remaining(start + Duration::from_secs(1)),
            Some(ICE_GRACE - Duration::from_secs(1))
        );

        ice.observe(
            IceConnectionState::Disconnected,
            start + Duration::from_secs(4),
        );
        assert_eq!(
            ice.remaining(start + Duration::from_secs(4)),
            Some(ICE_GRACE - Duration::from_secs(4)),
            "a nova queda não reinicia a contagem"
        );

        ice.observe(
            IceConnectionState::Connected,
            start + Duration::from_secs(9),
        );
        assert!(!ice.expired(start + Duration::from_secs(60)));
        assert_eq!(ice.remaining(start + Duration::from_secs(60)), None);

        ice.observe(
            IceConnectionState::Disconnected,
            start + Duration::from_secs(60),
        );
        assert!(
            !ice.expired(start + Duration::from_secs(60) + ICE_GRACE - Duration::from_millis(1))
        );
        assert!(ice.expired(start + Duration::from_secs(60) + ICE_GRACE));
    }

    #[test]
    fn the_ice_watch_forgets_a_blip_once_the_connection_returns() {
        let start = Instant::now();
        let mut ice = IceWatch::default();
        ice.observe(IceConnectionState::Disconnected, start);
        ice.observe(IceConnectionState::Checking, start + Duration::from_secs(2));
        assert_eq!(ice.remaining(start + Duration::from_secs(30)), None);
        assert!(!ice.expired(start + Duration::from_secs(30)));

        ice.observe(
            IceConnectionState::Disconnected,
            start + Duration::from_secs(40),
        );
        ice.observe(
            IceConnectionState::Completed,
            start + Duration::from_secs(41),
        );
        assert!(!ice.expired(start + Duration::from_secs(400)));
    }

    #[test]
    fn only_undecodable_requests_fail_a_full_queue() {
        let mut queue: VecDeque<Item> = VecDeque::new();
        for _ in 0..MAX_QUEUE {
            assert_eq!(
                incoming(&mut queue, &Request::HashTable.encode()),
                Incoming::Accepted
            );
        }
        assert_eq!(
            incoming(&mut queue, &Request::Chunk(7).encode()),
            Incoming::Ignored
        );
        assert_eq!(queue.len(), MAX_QUEUE);
        assert!(matches!(queue.back(), Some(Item::HashTable)));

        let mut empty: VecDeque<Item> = VecDeque::new();
        assert_eq!(incoming(&mut empty, &[0xff, 0xff]), Incoming::Invalid);
        assert!(empty.is_empty());
        assert_eq!(
            incoming(
                &mut empty,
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
            incoming(&mut empty, &Request::Cancel.encode()),
            Incoming::Cancel
        );
    }
}
