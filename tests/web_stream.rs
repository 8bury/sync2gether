use std::{
    collections::{HashMap, VecDeque},
    fs,
    net::SocketAddr,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use str0m::{
    Candidate, Event, Input, Output, Rtc,
    change::SdpAnswer,
    net::{Protocol, Receive},
};
use sync2gether::stream::{CHUNK_SIZE, ChunkIndex, StreamEvent, StreamPhase, webrtc};
use sync2gether_core::{
    chunks,
    datachannel::{self, Assembly, Item, Request},
};
use tokio::{net::UdpSocket, sync::mpsc};

fn write_fixture(name: &str, size: usize) -> (PathBuf, Vec<u8>) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".cache/web-stream-test");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    let data: Vec<u8> = (0..size)
        .map(|i| ((i.wrapping_mul(17) ^ (i >> 5)) & 0xff) as u8)
        .collect();
    fs::write(&path, &data).unwrap();
    (path, data)
}

struct Browser {
    rtc: Rtc,
    socket: std::net::UdpSocket,
    incoming: mpsc::UnboundedReceiver<(SocketAddr, Vec<u8>)>,
    local: SocketAddr,
    channel: Option<str0m::channel::ChannelId>,
    received: VecDeque<Vec<u8>>,
}

impl Browser {
    fn bind(advertised: Option<SocketAddr>) -> Self {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let local = advertised.unwrap_or_else(|| socket.local_addr().unwrap());
        let reader = socket.try_clone().unwrap();
        let (arrived, incoming) = mpsc::unbounded_channel();
        std::thread::spawn(move || {
            let mut buffer = vec![0; 2048];
            while let Ok((n, source)) = reader.recv_from(&mut buffer) {
                if arrived.send((source, buffer[..n].to_vec())).is_err() {
                    break;
                }
            }
        });
        let mut rtc = Rtc::builder().build(Instant::now());
        rtc.add_local_candidate(Candidate::host(local, "udp").unwrap());
        let mut browser = Self {
            rtc,
            socket,
            incoming,
            local,
            channel: None,
            received: VecDeque::new(),
        };
        browser.drain();
        browser
    }

    fn real(&self) -> SocketAddr {
        self.socket.local_addr().unwrap()
    }

    fn drain(&mut self) -> Instant {
        loop {
            match self.rtc.poll_output().unwrap() {
                Output::Timeout(at) => return at,
                Output::Transmit(transmit) => {
                    let _ = self
                        .socket
                        .send_to(&transmit.contents, transmit.destination);
                }
                Output::Event(Event::ChannelOpen(id, _)) => self.channel = Some(id),
                Output::Event(Event::ChannelData(data)) => self.received.push_back(data.data),
                Output::Event(_) => {}
            }
        }
    }

    async fn step(&mut self) {
        let deadline = self.drain();
        let wait = deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(50));
        let local = self.local;
        tokio::select! {
            received = self.incoming.recv() => {
                let (source, datagram) = received.unwrap();
                if let Ok(receive) = Receive::new(Protocol::Udp, source, local, &datagram) {
                    self.rtc.handle_input(Input::Receive(Instant::now(), receive)).unwrap();
                }
            }
            _ = tokio::time::sleep(wait) => {
                self.rtc.handle_input(Input::Timeout(Instant::now())).unwrap();
            }
        }
        self.drain();
    }

    fn request(&mut self, request: Request) {
        let id = self.channel.unwrap();
        let accepted = self
            .rtc
            .channel(id)
            .unwrap()
            .write(true, &request.encode())
            .unwrap();
        assert!(accepted);
        self.drain();
    }

    async fn fetch(&mut self, item: Item, max: usize) -> Vec<u8> {
        let mut assembly = Assembly::new(item);
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            while let Some(message) = self.received.pop_front() {
                let fragment = datachannel::decode(&message).unwrap();
                if fragment.item != item {
                    continue;
                }
                assert!(fragment.ok, "anfitrião recusou {item:?}");
                if let Some(done) = assembly.push(&fragment, max).unwrap() {
                    return done;
                }
            }
            assert!(Instant::now() < deadline, "resposta não chegou: {item:?}");
            self.step().await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn data_channel_streams_verified_chunks_and_cancels_queued_requests() {
    let size = CHUNK_SIZE as usize * 5 + 4_321;
    let (path, original) = write_fixture("filme.mp4", size);
    let (media, index) = ChunkIndex::compute_file(&path, CHUNK_SIZE).unwrap();
    let index = Arc::new(index);

    let mut browser = Browser::bind(None);
    let mut change = browser.rtc.sdp_api();
    change.add_channel(datachannel::LABEL.into());
    let (offer, pending) = change.apply().unwrap();
    browser.drain();

    let offer = offer.to_sdp_string();
    assert!(sync2gether::protocol::valid_sdp(&offer));
    let (answer, host) = webrtc::prepare(&offer, path, index.clone(), 30.0, false, true)
        .await
        .unwrap();
    assert!(sync2gether::protocol::valid_sdp(&answer));
    assert_eq!(host.chunk_size(), CHUNK_SIZE);
    assert_eq!(host.digest(), index.digest);
    let (events, mut events_rx) = mpsc::channel(64);
    let task = host.run(42, events);
    browser
        .rtc
        .sdp_api()
        .accept_answer(pending, SdpAnswer::from_sdp_string(&answer).unwrap())
        .unwrap();
    browser.drain();

    let deadline = Instant::now() + Duration::from_secs(20);
    while browser.channel.is_none() {
        assert!(Instant::now() < deadline, "canal de dados não abriu");
        browser.step().await;
    }

    browser.request(Request::HashTable);
    let table = browser.fetch(Item::HashTable, 1 << 20).await;
    let hashes = chunks::verify_table(&table, &index.digest, media.bytes, CHUNK_SIZE).unwrap();
    assert_eq!(hashes.len(), 6);

    for chunk in [5u32, 0, 3] {
        browser.request(Request::Chunk(chunk));
        let data = browser.fetch(Item::Chunk(chunk), CHUNK_SIZE as usize).await;
        let start = chunk as usize * CHUNK_SIZE as usize;
        assert_eq!(data, original[start..(start + data.len())]);
        assert!(chunks::chunk_matches(&hashes[chunk as usize], &data));
    }

    browser.request(Request::Chunk(99));
    let deadline = Instant::now() + Duration::from_secs(20);
    'refused: loop {
        while let Some(message) = browser.received.pop_front() {
            let fragment = datachannel::decode(&message).unwrap();
            if fragment.item == Item::Chunk(99) {
                assert!(!fragment.ok);
                break 'refused;
            }
        }
        assert!(Instant::now() < deadline, "recusa não chegou");
        browser.step().await;
    }

    let pipelined = [4u32, 1, 3, 0];
    for chunk in pipelined {
        browser.request(Request::Chunk(chunk));
    }
    for chunk in pipelined {
        let data = browser.fetch(Item::Chunk(chunk), CHUNK_SIZE as usize).await;
        assert!(
            chunks::chunk_matches(&hashes[chunk as usize], &data),
            "pedidos em sequência devem chegar inteiros e na ordem pedida"
        );
    }

    for chunk in [1u32, 2, 4] {
        browser.request(Request::Chunk(chunk));
    }
    browser.request(Request::Cancel);
    browser.request(Request::Chunk(2));
    let data = browser.fetch(Item::Chunk(2), CHUNK_SIZE as usize).await;
    assert!(chunks::chunk_matches(&hashes[2], &data));

    let mut streaming = false;
    while let Ok(event) = events_rx.try_recv() {
        if let StreamEvent::Telemetry { id: 42, telemetry } = event {
            streaming |= telemetry.phase == StreamPhase::Streaming && telemetry.is_sender;
        }
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while !streaming && Instant::now() < deadline {
        browser.step().await;
        while let Ok(event) = events_rx.try_recv() {
            if let StreamEvent::Telemetry { id: 42, telemetry } = event {
                streaming |= telemetry.phase == StreamPhase::Streaming;
            }
        }
    }
    assert!(streaming, "telemetria do anfitrião não indicou streaming");
    task.abort();
}

const LINK_DELAY: Duration = Duration::from_millis(100);
const LINK_BYTES_PER_SECOND: f64 = 20e6 / 8.0;

type Delayed = (Instant, Arc<std::net::UdpSocket>, SocketAddr, Vec<u8>);

fn delayer() -> std::sync::mpsc::Sender<Delayed> {
    let (tx, rx) = std::sync::mpsc::channel::<Delayed>();
    std::thread::spawn(move || {
        let mut free = Instant::now();
        while let Ok((arrived, socket, to, bytes)) = rx.recv() {
            let sending = Duration::from_secs_f64(bytes.len() as f64 / LINK_BYTES_PER_SECOND);
            free = free.max(arrived) + sending;
            if let Some(wait) = (free + LINK_DELAY).checked_duration_since(Instant::now()) {
                std::thread::sleep(wait);
            }
            let _ = socket.send_to(&bytes, to);
        }
    });
    tx
}

fn route_through_delay(
    facing_host: std::net::UdpSocket,
    answer: &str,
    browser: SocketAddr,
) -> String {
    let facing_host = Arc::new(facing_host);
    let to_browser = delayer();
    let to_host = delayer();
    let mut sides = HashMap::new();
    let mut rewritten = String::new();
    for line in answer.split_inclusive("\r\n") {
        let mut fields: Vec<String> = line.trim_end().split(' ').map(str::to_owned).collect();
        let host = line
            .starts_with("a=candidate")
            .then(|| {
                format!("{}:{}", fields.get(4)?, fields.get(5)?)
                    .parse::<SocketAddr>()
                    .ok()
            })
            .flatten();
        let Some(host) = host else {
            rewritten.push_str(line);
            continue;
        };
        let side = Arc::new(std::net::UdpSocket::bind("127.0.0.1:0").unwrap());
        let address = side.local_addr().unwrap();
        fields[4] = address.ip().to_string();
        fields[5] = address.port().to_string();
        rewritten.push_str(&fields.join(" "));
        rewritten.push_str("\r\n");
        let (reader, back, to_host) = (side.clone(), facing_host.clone(), to_host.clone());
        std::thread::spawn(move || {
            let mut buffer = vec![0; 2048];
            while let Ok((n, _)) = reader.recv_from(&mut buffer) {
                if to_host
                    .send((Instant::now(), back.clone(), host, buffer[..n].to_vec()))
                    .is_err()
                {
                    break;
                }
            }
        });
        sides.insert(host, side);
    }
    std::thread::spawn(move || {
        let mut buffer = vec![0; 2048];
        while let Ok((n, host)) = facing_host.recv_from(&mut buffer) {
            let Some(side) = sides.get(&host) else {
                continue;
            };
            if to_browser
                .send((Instant::now(), side.clone(), browser, buffer[..n].to_vec()))
                .is_err()
            {
                break;
            }
        }
    });
    rewritten
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_long_round_trip_does_not_cap_the_data_channel_at_one_small_window() {
    let count = 64u32;
    let size = CHUNK_SIZE as usize * count as usize;
    let (path, original) = write_fixture("longe.mp4", size);
    let (_, index) = ChunkIndex::compute_file(&path, CHUNK_SIZE).unwrap();

    let facing_host = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut browser = Browser::bind(Some(facing_host.local_addr().unwrap()));
    let real = browser.real();
    let mut change = browser.rtc.sdp_api();
    change.add_channel(datachannel::LABEL.into());
    let (offer, pending) = change.apply().unwrap();
    browser.drain();
    let (answer, host) = webrtc::prepare(
        &offer.to_sdp_string(),
        path,
        Arc::new(index),
        30.0,
        false,
        true,
    )
    .await
    .unwrap();
    let through_link = route_through_delay(facing_host, &answer, real);
    assert!(through_link.contains("a=candidate"));
    let (events, mut events_rx) = mpsc::channel(64);
    tokio::spawn(async move { while events_rx.recv().await.is_some() {} });
    let task = host.run(7, events);
    browser
        .rtc
        .sdp_api()
        .accept_answer(pending, SdpAnswer::from_sdp_string(&through_link).unwrap())
        .unwrap();
    browser.drain();
    let deadline = Instant::now() + Duration::from_secs(20);
    while browser.channel.is_none() {
        assert!(
            Instant::now() < deadline,
            "canal de dados não abriu pelo link lento"
        );
        browser.step().await;
    }

    let started = Instant::now();
    let window = 8u32;
    let mut next = 0;
    while next < window {
        browser.request(Request::Chunk(next));
        next += 1;
    }
    for chunk in 0..count {
        let data = browser.fetch(Item::Chunk(chunk), CHUNK_SIZE as usize).await;
        let start = chunk as usize * CHUNK_SIZE as usize;
        assert_eq!(data, original[start..start + data.len()]);
        if next < count {
            browser.request(Request::Chunk(next));
            next += 1;
        }
    }
    let elapsed = started.elapsed().as_secs_f64();
    let rate = size as f64 / elapsed;
    let round_trip = 2.0 * LINK_DELAY.as_secs_f64();
    let one_small_window = 128.0 * 1024.0 / round_trip;
    assert!(
        rate > 2.0 * one_small_window,
        "{:.2} MB/s em {elapsed:.1} s; com 128 KiB por ida e volta seriam no máximo {:.2} MB/s",
        rate / 1e6,
        one_small_window / 1e6
    );
    task.abort();
}

#[tokio::test]
async fn offers_that_are_not_sdp_are_refused() {
    let (path, _) = write_fixture("recusa.mp4", 4096);
    let (_, index) = ChunkIndex::compute_file(&path, CHUNK_SIZE).unwrap();
    let result = webrtc::prepare("bobagem", path, Arc::new(index), 1.0, false, true).await;
    assert!(result.is_err());
}

async fn sample_offer() -> String {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let local = socket.local_addr().unwrap();
    let mut rtc = Rtc::builder().build(Instant::now());
    rtc.add_local_candidate(Candidate::host(local, "udp").unwrap());
    let mut change = rtc.sdp_api();
    change.add_channel(datachannel::LABEL.into());
    let (offer, _pending) = change.apply().unwrap();
    offer.to_sdp_string()
}

async fn connected_host(
    path: PathBuf,
    index: Arc<ChunkIndex>,
) -> (
    Browser,
    tokio::task::JoinHandle<()>,
    mpsc::Receiver<StreamEvent>,
) {
    let mut browser = Browser::bind(None);
    let mut change = browser.rtc.sdp_api();
    change.add_channel(datachannel::LABEL.into());
    let (offer, pending) = change.apply().unwrap();
    browser.drain();
    let (answer, host) = webrtc::prepare(&offer.to_sdp_string(), path, index, 30.0, false, true)
        .await
        .unwrap();
    let (events, events_rx) = mpsc::channel(64);
    let task = host.run(9, events);
    browser
        .rtc
        .sdp_api()
        .accept_answer(pending, SdpAnswer::from_sdp_string(&answer).unwrap())
        .unwrap();
    browser.drain();
    let deadline = Instant::now() + Duration::from_secs(20);
    while browser.channel.is_none() {
        assert!(Instant::now() < deadline, "canal de dados não abriu");
        browser.step().await;
    }
    (browser, task, events_rx)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_offer_reuses_the_cached_media() {
    let (path, _) = write_fixture("cache.mp4", CHUNK_SIZE as usize + 4_321);
    let (_, index) = ChunkIndex::compute_file(&path, CHUNK_SIZE).unwrap();
    let index = Arc::new(index);
    let offer = sample_offer().await;

    let (first, host) = webrtc::prepare(&offer, path.clone(), index.clone(), 12.0, false, true)
        .await
        .unwrap();
    assert!(sync2gether::protocol::valid_sdp(&first));
    let cached = host.cached_media();
    assert!(Arc::ptr_eq(&cached.subtitles, &host.embedded_subtitles()));

    let (answer, again) = webrtc::prepare_with_cache(
        &offer,
        path.clone(),
        index.clone(),
        12.0,
        false,
        true,
        Some(cached),
    )
    .await
    .unwrap();
    assert!(sync2gether::protocol::valid_sdp(&answer));
    assert_eq!(again.chunk_size(), CHUNK_SIZE);
    assert_eq!(again.digest(), index.digest);
    assert_eq!(again.media_path(), path.as_path());
    assert_eq!(again.subtitle_tracks(), host.subtitle_tracks());
    assert!(Arc::ptr_eq(
        &again.cached_media().subtitles,
        &host.cached_media().subtitles
    ));

    let (fresh, _) = webrtc::prepare_with_cache(&offer, path, index, 12.0, false, true, None)
        .await
        .unwrap();
    assert!(sync2gether::protocol::valid_sdp(&fresh));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repeated_requests_for_the_same_chunk_are_answered_once() {
    let count = 8u32;
    let size = CHUNK_SIZE as usize * count as usize;
    let (path, original) = write_fixture("repetido.mp4", size);
    let (_, index) = ChunkIndex::compute_file(&path, CHUNK_SIZE).unwrap();
    let index = Arc::new(index);
    let (mut browser, task, _events) = connected_host(path, index.clone()).await;

    for chunk in 0..count {
        browser.request(Request::Chunk(chunk));
    }
    for _ in 0..3 {
        browser.request(Request::Chunk(7));
    }

    let mut answers = HashMap::<Item, usize>::new();
    let mut assembly = Assembly::new(Item::Chunk(7));
    let mut seven: Option<Vec<u8>> = None;
    let mut completed = 0usize;
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        while let Some(message) = browser.received.pop_front() {
            let fragment = datachannel::decode(&message).unwrap();
            if fragment.offset == 0 {
                *answers.entry(fragment.item).or_default() += 1;
            }
            if fragment.offset + fragment.data.len() as u32 == fragment.total {
                completed += 1;
            }
            if fragment.item == Item::Chunk(7) && seven.is_none() {
                seven = assembly.push(&fragment, CHUNK_SIZE as usize).unwrap();
            }
        }
        if completed >= count as usize {
            break;
        }
        browser.step().await;
    }
    assert_eq!(
        answers.get(&Item::Chunk(7)),
        Some(&1),
        "o mesmo pedido não pode ser atendido duas vezes"
    );
    assert_eq!(answers.get(&Item::Chunk(6)), Some(&1));
    assert_eq!(answers.len(), count as usize);

    let data = seven.expect("o trecho pedido não foi entregue");
    let start = 7 * CHUNK_SIZE as usize;
    assert_eq!(data, original[start..start + data.len()]);
    assert!(chunks::chunk_matches(&index.hashes[7], &data));
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn control_requests_are_answered_before_queued_chunks() {
    let count = 6u32;
    let late = 4u32;
    let size = CHUNK_SIZE as usize * count as usize;
    let (path, _) = write_fixture("prioridade.mp4", size);
    let (_, index) = ChunkIndex::compute_file(&path, CHUNK_SIZE).unwrap();
    let (mut browser, task, _events) = connected_host(path, Arc::new(index)).await;

    for chunk in 0..count {
        browser.request(Request::Chunk(chunk));
    }
    browser.request(Request::MseIndex);

    let mut order: Vec<Item> = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        while let Some(message) = browser.received.pop_front() {
            let fragment = datachannel::decode(&message).unwrap();
            if !order.contains(&fragment.item) {
                order.push(fragment.item);
            }
        }
        if order.contains(&Item::MseIndex) && order.contains(&Item::Chunk(late)) {
            break;
        }
        browser.step().await;
    }
    let position = |item: Item| order.iter().position(|seen| *seen == item);
    let control = position(Item::MseIndex).expect("o pedido de controle não foi respondido");
    let queued = position(Item::Chunk(late)).expect("os trechos não foram respondidos");
    assert!(
        control < queued,
        "um pedido de controle esperou atrás dos trechos: {order:?}"
    );
    task.abort();
}
