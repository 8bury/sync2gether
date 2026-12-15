use std::{fs, path::PathBuf, sync::Arc, time::Duration};
use sync2gether::{
    protocol::{Media, WebStreamAnswer},
    stream::{CHUNK_SIZE, ChunkIndex, StreamEvent, StreamPhase, guest, webrtc},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::mpsc,
};

fn write_fixture(name: &str, size: usize) -> (PathBuf, Vec<u8>) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".cache/stream-e2e-test");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    let data: Vec<u8> = (0..size)
        .map(|i| ((i.wrapping_mul(31) ^ (i >> 7)) & 0xff) as u8)
        .collect();
    fs::write(&path, &data).unwrap();
    (path, data)
}

async fn http_range(url: &str, start: u64, end: u64) -> Vec<u8> {
    let stripped = url.strip_prefix("http://").unwrap();
    let (addr, path) = stripped.split_once('/').unwrap();
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let req = format!("GET /{path} HTTP/1.1\r\nHost: {addr}\r\nRange: bytes={start}-{end}\r\n\r\n");
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut resp = Vec::new();
    stream.read_to_end(&mut resp).await.unwrap();
    let split = resp.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let headers = std::str::from_utf8(&resp[..split]).unwrap();
    assert!(
        headers.starts_with("HTTP/1.1 206 Partial Content"),
        "unexpected status: {headers}"
    );
    resp[split + 4..].to_vec()
}

fn make_answer(
    id: u64,
    sdp: String,
    media: Media,
    file_name: &str,
    duration: f64,
    host: &webrtc::WebHost,
) -> WebStreamAnswer {
    WebStreamAnswer {
        id,
        sdp,
        media,
        file_name: file_name.into(),
        duration,
        chunk_size: host.chunk_size(),
        hash_table_digest: host.digest().to_owned(),
        mse: host.mse_info(),
        subtitle_tracks: host.subtitle_tracks(),
    }
}

fn tamper_sdp_fingerprint(sdp: &str) -> String {
    sdp.lines()
        .map(|line| {
            if let Some(prefix) = line.strip_prefix("a=fingerprint:sha-256 ") {
                let mut bytes: Vec<String> = prefix.split(':').map(str::to_owned).collect();
                if let Some(first) = bytes.first_mut() {
                    *first = if first == "00" {
                        "FF".into()
                    } else {
                        "00".into()
                    };
                }
                format!("a=fingerprint:sha-256 {}", bytes.join(":"))
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\r\n")
        + "\r\n"
}

#[tokio::test]
async fn webrtc_p2p_streams_random_ranges_survives_host_disconnect_when_complete() {
    let size = (CHUNK_SIZE as usize) * 6 + 13_371;
    let (path, original) = write_fixture("movie.mkv", size);
    let (media, index) = ChunkIndex::compute_file(&path, CHUNK_SIZE).unwrap();
    let index = Arc::new(index);

    let (host_tx, mut host_rx) = mpsc::channel(32);
    let (guest_tx, mut guest_rx) = mpsc::channel(32);

    let cache_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".cache/stream-e2e-cache");
    let _ = fs::remove_dir_all(&cache_dir);

    let (offer, guest_pending) =
        guest::prepare_offer(1, false, true, Some(cache_dir.clone()), None)
            .await
            .unwrap();
    assert!(offer.valid());

    let (sdp, host) =
        webrtc::prepare_raw(&offer.sdp, path.clone(), index.clone(), 120.0, false, true)
            .await
            .unwrap();
    let answer = make_answer(1, sdp, media.clone(), "movie.mkv", 120.0, &host);
    assert!(answer.valid());

    let host_task = host.run(1, host_tx);
    let guest_task = guest_pending.connect(answer, guest_tx);

    let ready_url = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match guest_rx.recv().await.unwrap() {
                StreamEvent::Ready {
                    url,
                    media: ready_media,
                    telemetry,
                    ..
                } => {
                    assert_eq!(ready_media, media);
                    assert_eq!(telemetry.phase, StreamPhase::Streaming);
                    assert!(telemetry.link_bps.unwrap_or(0) > 0);
                    return url;
                }
                StreamEvent::Failed { error, .. } => panic!("guest stream failed: {error}"),
                StreamEvent::Disconnected { reason, .. } => {
                    panic!("guest stream disconnected early: {reason}")
                }
                StreamEvent::Ended { .. } => panic!("guest stream ended early"),
                StreamEvent::Telemetry { .. } => {}
            }
        }
    })
    .await
    .unwrap();

    let head = http_range(&ready_url, 0, 4095).await;
    assert_eq!(head, original[0..4096]);

    let tail_start = (size - 8192) as u64;
    let tail = http_range(&ready_url, tail_start, (size - 1) as u64).await;
    assert_eq!(tail, original[tail_start as usize..]);

    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match guest_rx.recv().await {
                Some(StreamEvent::Telemetry { telemetry, .. })
                    if telemetry.phase == StreamPhase::Complete =>
                {
                    assert_eq!(telemetry.cached_bytes, size as u64);
                    break;
                }
                Some(StreamEvent::Failed { error, .. }) => panic!("unexpected failure: {error}"),
                _ => {}
            }
        }
    })
    .await
    .unwrap();

    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if matches!(host_rx.recv().await, Some(StreamEvent::Ended { id: 1 })) {
                break;
            }
        }
    })
    .await
    .unwrap();
    host_task.abort();

    let mid_start = (CHUNK_SIZE as usize * 3 - 500) as u64;
    let mid_end = mid_start + 50_000;
    let mid = http_range(&ready_url, mid_start, mid_end).await;
    assert_eq!(mid, original[mid_start as usize..=mid_end as usize]);

    guest_task.abort();

    let resumed = sync2gether::stream::cache::ChunkCache::open(
        &cache_dir,
        &media.hash,
        &index.digest,
        size as u64,
        CHUNK_SIZE,
        Arc::new(index.hashes.clone()),
    )
    .unwrap();
    assert!(resumed.is_complete());
    assert_eq!(resumed.stats().cached_bytes, size as u64);

    let _ = fs::remove_dir_all(&cache_dir);
    let _ = fs::remove_file(&path);
}

#[tokio::test]
async fn mismatched_full_file_hash_wipes_poisoned_cache_and_fails() {
    let size = (CHUNK_SIZE as usize) * 2 + 1234;
    let (path, _) = write_fixture("poison.mkv", size);
    let (mut media, index) = ChunkIndex::compute_file(&path, CHUNK_SIZE).unwrap();
    media.hash = "f".repeat(64);

    let (host_tx, _host_rx) = mpsc::channel(16);
    let (guest_tx, mut guest_rx) = mpsc::channel(16);

    let cache_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".cache/stream-poison-cache");
    let _ = fs::remove_dir_all(&cache_dir);

    let (offer, guest_pending) =
        guest::prepare_offer(10, false, true, Some(cache_dir.clone()), None)
            .await
            .unwrap();
    let (sdp, host) =
        webrtc::prepare_raw(&offer.sdp, path.clone(), Arc::new(index), 30.0, false, true)
            .await
            .unwrap();
    let answer = make_answer(10, sdp, media, "poison.mkv", 30.0, &host);

    let host_task = host.run(10, host_tx);
    let guest_task = guest_pending.connect(answer, guest_tx);

    let failed = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match guest_rx.recv().await {
                Some(StreamEvent::Failed { .. }) => return true,
                Some(StreamEvent::Telemetry { telemetry, .. })
                    if telemetry.phase == StreamPhase::Complete =>
                {
                    panic!("mismatched full-file hash must never complete")
                }
                None => return false,
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    assert!(failed);
    assert!(
        !cache_dir.exists(),
        "poisoned cache directory must be wiped"
    );

    guest_task.abort();
    host_task.abort();
    let _ = fs::remove_file(&path);
}

#[tokio::test]
async fn aborting_guest_stops_transfer_and_notifies_host() {
    let size = (CHUNK_SIZE as usize) * 8;
    let (path, _) = write_fixture("abort.mkv", size);
    let (media, index) = ChunkIndex::compute_file(&path, CHUNK_SIZE).unwrap();

    let (host_tx, mut host_rx) = mpsc::channel(32);
    let (guest_tx, mut guest_rx) = mpsc::channel(32);

    let cache_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".cache/stream-abort-cache");
    let _ = fs::remove_dir_all(&cache_dir);

    let (offer, guest_pending) =
        guest::prepare_offer(11, false, true, Some(cache_dir.clone()), None)
            .await
            .unwrap();
    let (sdp, host) =
        webrtc::prepare_raw(&offer.sdp, path.clone(), Arc::new(index), 60.0, false, true)
            .await
            .unwrap();
    let answer = make_answer(11, sdp, media, "abort.mkv", 60.0, &host);

    let host_task = host.run(11, host_tx);
    let guest_task = guest_pending.connect(answer, guest_tx);

    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if matches!(guest_rx.recv().await, Some(StreamEvent::Ready { .. })) {
                break;
            }
        }
    })
    .await
    .unwrap();

    guest_task.abort();

    let host_ended = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if matches!(host_rx.recv().await, Some(StreamEvent::Ended { id: 11 })) {
                return true;
            }
        }
    })
    .await
    .unwrap();
    assert!(host_ended);

    host_task.abort();
    let _ = fs::remove_dir_all(&cache_dir);
    let _ = fs::remove_file(&path);
}

#[tokio::test]
async fn mismatched_dtls_fingerprint_rejects_p2p_connection() {
    let (path, _) = write_fixture("reject.mkv", 64 * 1024);
    let (media, index) = ChunkIndex::compute_file(&path, CHUNK_SIZE).unwrap();
    let (host_tx, _host_rx) = mpsc::channel(16);
    let (guest_tx, mut guest_rx) = mpsc::channel(16);

    let (offer, guest_pending) = guest::prepare_offer(2, false, true, None, None)
        .await
        .unwrap();
    let (sdp, host) =
        webrtc::prepare_raw(&offer.sdp, path.clone(), Arc::new(index), 10.0, false, true)
            .await
            .unwrap();
    let mut answer = make_answer(2, sdp, media, "reject.mkv", 10.0, &host);
    answer.sdp = tamper_sdp_fingerprint(&answer.sdp);

    let host_task = host.run(2, host_tx);
    let guest_task = guest_pending.connect(answer, guest_tx);

    let failed = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            match guest_rx.recv().await {
                Some(StreamEvent::Failed { .. }) => return true,
                Some(StreamEvent::Ready { .. }) => {
                    panic!("tampered fingerprint must never connect")
                }
                Some(StreamEvent::Telemetry { .. }) => {}
                Some(StreamEvent::Disconnected { .. }) => {}
                Some(StreamEvent::Ended { .. }) | None => return false,
            }
        }
    })
    .await
    .unwrap();
    assert!(failed);

    guest_task.abort();
    host_task.abort();
    let _ = fs::remove_file(&path);
}

#[tokio::test]
async fn guest_reconnects_reusing_live_cache_and_http_proxy_after_host_drop() {
    let size = (CHUNK_SIZE as usize) * 8 + 4321;
    let (path, original) = write_fixture("reconnect.mkv", size);
    let (media, index) = ChunkIndex::compute_file(&path, CHUNK_SIZE).unwrap();
    let index = Arc::new(index);
    let cache_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".cache/stream-reconnect-cache");
    let _ = fs::remove_dir_all(&cache_dir);

    let (host_tx_1, _host_rx_1) = mpsc::channel(32);
    let (guest_tx_1, mut guest_rx_1) = mpsc::channel(32);
    let (offer_1, guest_pending_1) =
        guest::prepare_offer(21, false, true, Some(cache_dir.clone()), None)
            .await
            .unwrap();
    let (sdp_1, host_1) =
        webrtc::prepare_raw(&offer_1.sdp, path.clone(), index.clone(), 60.0, false, true)
            .await
            .unwrap();
    let answer_1 = make_answer(21, sdp_1, media.clone(), "reconnect.mkv", 60.0, &host_1);
    let host_task_1 = host_1.run(21, host_tx_1);
    let guest_task_1 = guest_pending_1.connect(answer_1, guest_tx_1);

    let (url, cache, _proxy) = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match guest_rx_1.recv().await.unwrap() {
                StreamEvent::Ready {
                    url, cache, proxy, ..
                } => return (url, cache, proxy),
                StreamEvent::Failed { error, .. } => panic!("first connect failed: {error}"),
                _ => {}
            }
        }
    })
    .await
    .unwrap();

    host_task_1.abort();
    guest_task_1.abort();
    cache.release_in_flight();

    let (host_tx_2, _host_rx_2) = mpsc::channel(32);
    let (guest_tx_2, mut guest_rx_2) = mpsc::channel(32);
    let (offer_2, guest_pending_2) = guest::prepare_offer(
        22,
        false,
        true,
        Some(cache_dir.clone()),
        Some(cache.clone()),
    )
    .await
    .unwrap();
    let (sdp_2, host_2) =
        webrtc::prepare_raw(&offer_2.sdp, path.clone(), index.clone(), 60.0, false, true)
            .await
            .unwrap();
    let answer_2 = make_answer(22, sdp_2, media.clone(), "reconnect.mkv", 60.0, &host_2);
    let host_task_2 = host_2.run(22, host_tx_2);
    let guest_task_2 = guest_pending_2.connect(answer_2, guest_tx_2);

    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match guest_rx_2.recv().await {
                Some(StreamEvent::Telemetry { telemetry, .. })
                    if telemetry.phase == StreamPhase::Complete =>
                {
                    assert_eq!(telemetry.cached_bytes, size as u64);
                    assert_eq!(telemetry.cached_ranges, vec![(0, 1000)]);
                    break;
                }
                Some(StreamEvent::Ready { .. }) => {
                    panic!("reconnecting with existing cache must not emit Ready")
                }
                Some(StreamEvent::Failed { error, .. }) => panic!("reconnect failed: {error}"),
                _ => {}
            }
        }
    })
    .await
    .unwrap();

    let slice = http_range(&url, 1024, 9215).await;
    assert_eq!(slice, original[1024..9216]);

    guest_task_2.abort();
    host_task_2.abort();
    let _ = fs::remove_dir_all(&cache_dir);
    let _ = fs::remove_file(&path);
}
