use super::{
    BitrateAdvice, ChunkIndex, StreamEvent, StreamPhase, StreamTelemetry,
    cache::{ChunkCache, default_cache_dir},
    compute_bitrate_advice, file_bitrate_bps, http,
    nat::{self, Happening, IceWatch},
};
use crate::protocol::{WebStreamAnswer, WebStreamOffer};
use std::{
    collections::{HashMap, VecDeque},
    io,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Weak},
    time::{Duration, Instant},
};
use str0m::{
    Input, Rtc,
    change::{SdpAnswer, SdpPendingOffer},
    channel::ChannelId,
    net::{Protocol, Receive},
};
use sync2gether_core::datachannel::{self, Assembly, Item, Request};
use tokio::{
    net::UdpSocket,
    sync::mpsc,
    task::{JoinHandle, JoinSet},
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const TABLE_TIMEOUT: Duration = Duration::from_secs(10);
const CHUNK_TIMEOUT: Duration = Duration::from_secs(10);
const TELEMETRY_INTERVAL: Duration = Duration::from_millis(400);
const PIPELINE: usize = 6;
const MAX_HASH_TABLE_BYTES: usize = 16 * 1024 * 1024;

struct RtcSession {
    rtc: Rtc,
    sockets: HashMap<SocketAddr, Arc<UdpSocket>>,
    channel: Option<ChannelId>,
}

impl RtcSession {
    fn drain(&mut self, happenings: &mut Vec<Happening>) -> Result<Instant, String> {
        nat::drain_rtc(&mut self.rtc, &self.sockets, happenings)
    }

    fn send_request(&mut self, request: Request) -> Result<(), String> {
        let Some(open) = self.channel else {
            return Err(crate::i18n::text().stream_errors.interrupted.into());
        };
        let Some(mut handle) = self.rtc.channel(open) else {
            return Err(crate::i18n::text().stream_errors.interrupted.into());
        };
        let accepted = handle
            .write(true, &request.encode())
            .map_err(|_| crate::i18n::text().stream_errors.interrupted.to_owned())?;
        if !accepted {
            return Err(crate::i18n::text().stream_errors.interrupted.into());
        }
        Ok(())
    }
}

impl Drop for RtcSession {
    fn drop(&mut self) {
        nat::close_rtc_channel(&mut self.rtc, &self.sockets, self.channel.take());
    }
}

struct CacheGuard {
    cache: Arc<ChunkCache>,
    proxy: Option<Weak<http::LocalProxy>>,
}

impl Drop for CacheGuard {
    fn drop(&mut self) {
        if let Some(proxy) = &self.proxy
            && proxy.strong_count() == 0
        {
            self.cache
                .close_with_error(crate::i18n::text().stream_errors.ended.into());
        }
    }
}

pub struct GuestPending {
    pub id: u64,
    rtc: Rtc,
    pending: SdpPendingOffer,
    sockets: HashMap<SocketAddr, Arc<UdpSocket>>,
    cache_dir: Option<PathBuf>,
    existing_cache: Option<Arc<ChunkCache>>,
}

pub async fn prepare_offer(
    id: u64,
    stun: bool,
    allow_loopback: bool,
    cache_dir: Option<PathBuf>,
    existing_cache: Option<Arc<ChunkCache>>,
) -> Result<(WebStreamOffer, GuestPending), String> {
    let (mut rtc, sockets) = nat::bind_rtc(stun, allow_loopback).await?;
    let mut change = rtc.sdp_api();
    change.add_channel(datachannel::LABEL.into());
    let (offer, pending) = change
        .apply()
        .ok_or_else(|| crate::i18n::text().stream_errors.web_answer.to_owned())?;
    nat::drain_rtc(&mut rtc, &sockets, &mut Vec::new())?;
    let offer = WebStreamOffer {
        id,
        sdp: offer.to_sdp_string(),
    };
    let state = GuestPending {
        id,
        rtc,
        pending,
        sockets,
        cache_dir,
        existing_cache,
    };
    Ok((offer, state))
}

enum GuestOutcome {
    Ended,
    Disconnected(String),
}

impl GuestPending {
    pub fn clear_existing_cache(&mut self) {
        self.existing_cache = None;
    }

    pub fn connect(
        self,
        answer: WebStreamAnswer,
        events: mpsc::Sender<StreamEvent>,
    ) -> JoinHandle<()> {
        let id = self.id;
        tokio::spawn(async move {
            match run_guest(self, answer, events.clone()).await {
                Ok(GuestOutcome::Ended) => {
                    let _ = events.send(StreamEvent::Ended { id }).await;
                }
                Ok(GuestOutcome::Disconnected(reason)) => {
                    let _ = events.send(StreamEvent::Disconnected { id, reason }).await;
                }
                Err(error) => {
                    let _ = events.send(StreamEvent::Failed { id, error }).await;
                }
            }
        })
    }
}

async fn run_guest(
    pending: GuestPending,
    answer: WebStreamAnswer,
    events: mpsc::Sender<StreamEvent>,
) -> Result<GuestOutcome, String> {
    let GuestPending {
        id,
        mut rtc,
        pending,
        sockets,
        cache_dir,
        existing_cache,
    } = pending;

    let reconnecting = existing_cache.is_some();
    let file_bitrate = file_bitrate_bps(answer.media.bytes, answer.duration);
    let initial_stats = existing_cache.as_ref().map(|c| c.stats());
    let _ = events
        .send(StreamEvent::Telemetry {
            id,
            telemetry: StreamTelemetry {
                active: true,
                is_sender: false,
                phase: if reconnecting {
                    StreamPhase::Reconnecting
                } else {
                    StreamPhase::Connecting
                },
                file_bitrate_bps: file_bitrate,
                cached_bytes: initial_stats.as_ref().map_or(0, |s| s.cached_bytes),
                total_bytes: answer.media.bytes,
                buffered_ahead_bytes: initial_stats.as_ref().map_or(0, |s| s.buffered_ahead_bytes),
                chunks_cached: initial_stats.as_ref().map_or(0, |s| s.chunks_cached),
                chunks_total: initial_stats.as_ref().map_or(0, |s| s.chunks_total),
                cached_ranges: initial_stats
                    .as_ref()
                    .map(|s| s.cached_ranges.clone())
                    .unwrap_or_default(),
                ..Default::default()
            },
        })
        .await;

    let sdp_answer = SdpAnswer::from_sdp_string(&answer.sdp)
        .map_err(|_| crate::i18n::text().stream_errors.web_answer.to_owned())?;
    rtc.sdp_api()
        .accept_answer(pending, sdp_answer)
        .map_err(|_| crate::i18n::text().stream_errors.web_answer.to_owned())?;

    let mut session = RtcSession {
        rtc,
        sockets,
        channel: None,
    };
    let (mut packets, _readers) = nat::spawn_udp_readers(&session.sockets);
    let mut happenings = Vec::new();
    let mut ice = IceWatch::default();
    let mut peer_addr: Option<SocketAddr> = None;

    wait_open(
        &mut session,
        &mut packets,
        &mut ice,
        &mut peer_addr,
        &mut happenings,
    )
    .await?;

    let probe_stats = existing_cache.as_ref().map(|c| c.stats());
    let _ = events
        .send(StreamEvent::Telemetry {
            id,
            telemetry: StreamTelemetry {
                active: true,
                is_sender: false,
                phase: if reconnecting {
                    StreamPhase::Reconnecting
                } else {
                    StreamPhase::Probing
                },
                peer_addr,
                file_bitrate_bps: file_bitrate,
                cached_bytes: probe_stats.as_ref().map_or(0, |s| s.cached_bytes),
                total_bytes: answer.media.bytes,
                buffered_ahead_bytes: probe_stats.as_ref().map_or(0, |s| s.buffered_ahead_bytes),
                chunks_cached: probe_stats.as_ref().map_or(0, |s| s.chunks_cached),
                chunks_total: probe_stats.as_ref().map_or(0, |s| s.chunks_total),
                cached_ranges: probe_stats
                    .as_ref()
                    .map(|s| s.cached_ranges.clone())
                    .unwrap_or_default(),
                ..Default::default()
            },
        })
        .await;

    let mut link_bps: Option<u64> = None;
    let (cache, proxy) = if let Some(existing) = existing_cache {
        existing.release_in_flight();
        (existing, None)
    } else {
        let table_started = Instant::now();
        let raw_table = fetch_item(
            &mut session,
            &mut packets,
            &mut ice,
            &mut peer_addr,
            &mut happenings,
            Request::HashTable,
            Item::HashTable,
            MAX_HASH_TABLE_BYTES,
            TABLE_TIMEOUT,
        )
        .await
        .map_err(|e| (crate::i18n::text().stream_errors.table_receive)(&e))?;
        let table_elapsed = table_started.elapsed().as_secs_f64().max(0.001);
        let hashes = ChunkIndex::deserialize_verified(
            &raw_table,
            &answer.hash_table_digest,
            answer.media.bytes,
            answer.chunk_size,
        )
        .map_err(|e| (crate::i18n::text().stream_errors.table_invalid)(&e.to_string()))?;

        let dir = cache_dir.unwrap_or_else(|| default_cache_dir(&answer.media.hash));
        let cache = ChunkCache::open_async(
            dir,
            answer.media.hash.clone(),
            answer.hash_table_digest.clone(),
            answer.media.bytes,
            answer.chunk_size,
            Arc::new(hashes),
        )
        .await
        .map_err(|e| (crate::i18n::text().stream_errors.open_cache)(&e.to_string()))?;

        if let Some((first_idx, _)) = cache.try_next_chunk() {
            let chunk_started = Instant::now();
            match fetch_item(
                &mut session,
                &mut packets,
                &mut ice,
                &mut peer_addr,
                &mut happenings,
                Request::Chunk(first_idx),
                Item::Chunk(first_idx),
                answer.chunk_size as usize,
                CHUNK_TIMEOUT,
            )
            .await
            {
                Ok(data) => {
                    let len = data.len();
                    let elapsed = chunk_started.elapsed().as_secs_f64().max(0.001);
                    cache
                        .complete_chunk(first_idx, data)
                        .await
                        .map_err(|e| e.to_string())?;
                    link_bps = Some(((len as f64 * 8.0) / elapsed).max(1.0) as u64);
                }
                Err(err) => {
                    cache.release_chunk(first_idx);
                    return Err(err);
                }
            }
        } else {
            link_bps =
                Some(((raw_table.len().max(1) as f64 * 8.0) / table_elapsed).max(1.0) as u64);
        }

        let proxy = Arc::new(
            http::start(cache.clone(), &answer.file_name)
                .await
                .map_err(|e| (crate::i18n::text().stream_errors.start_proxy)(&e.to_string()))?,
        );
        (cache, Some(proxy))
    };

    let _cache_guard = CacheGuard {
        cache: cache.clone(),
        proxy: proxy.as_ref().map(Arc::downgrade),
    };
    let _keep_proxy = proxy;

    let stats = cache.stats();
    let initial_telemetry = StreamTelemetry {
        active: true,
        is_sender: false,
        phase: StreamPhase::Streaming,
        peer_addr,
        link_bps,
        file_bitrate_bps: file_bitrate,
        transfer_bps: link_bps.unwrap_or(0),
        cached_bytes: stats.cached_bytes,
        total_bytes: stats.total_bytes,
        buffered_ahead_bytes: stats.buffered_ahead_bytes,
        chunks_cached: stats.chunks_cached,
        chunks_total: stats.chunks_total,
        advice: compute_bitrate_advice(
            link_bps,
            file_bitrate,
            stats.total_bytes.saturating_sub(stats.cached_bytes),
        ),
        cached_ranges: stats.cached_ranges,
    };

    if let Some(proxy) = &_keep_proxy {
        if events
            .send(StreamEvent::Ready {
                id,
                url: proxy.url.clone(),
                media: answer.media.clone(),
                file_name: answer.file_name.clone(),
                hash_table_digest: answer.hash_table_digest.clone(),
                cache: cache.clone(),
                proxy: proxy.clone(),
                telemetry: initial_telemetry,
            })
            .await
            .is_err()
        {
            return Ok(GuestOutcome::Ended);
        }
    } else if events
        .send(StreamEvent::Telemetry {
            id,
            telemetry: initial_telemetry,
        })
        .await
        .is_err()
    {
        return Ok(GuestOutcome::Ended);
    }

    let mut in_flight: VecDeque<(u32, bool)> = VecDeque::new();
    let mut assembly: Option<Assembly> = None;
    let mut writes: JoinSet<(u32, u64, io::Result<()>)> = JoinSet::new();
    let mut bytes_received = 0u64;
    let mut prev_bytes = 0u64;
    let mut prev_at = Instant::now();
    let mut ewma_bps = link_bps.unwrap_or(0) as f64;
    let mut last_progress = Instant::now();
    let mut interval = tokio::time::interval(TELEMETRY_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut full_verified = false;
    let mut deadline = session.drain(&mut happenings)?;

    loop {
        let mut peer_closed = false;
        for happening in happenings.drain(..) {
            match happening {
                Happening::Data(from, bytes) if session.channel == Some(from) => {
                    let Ok(fragment) = datachannel::decode(&bytes) else {
                        continue;
                    };
                    let Item::Chunk(idx) = fragment.item else {
                        continue;
                    };
                    if !in_flight.iter().any(|(i, _)| *i == idx) {
                        continue;
                    }
                    last_progress = Instant::now();
                    if !fragment.ok {
                        remove_in_flight(&mut in_flight, idx);
                        if assembly.as_ref().is_some_and(|a| a.item() == fragment.item) {
                            assembly = None;
                        }
                        if let Err(msg) = cache.record_chunk_failure(idx, "chunk error") {
                            drain_writes(&mut writes, &cache).await?;
                            return Err(msg);
                        }
                        continue;
                    }
                    if assembly.as_ref().is_none_or(|a| a.item() != fragment.item) {
                        if fragment.offset != 0 {
                            continue;
                        }
                        assembly = Some(Assembly::new(fragment.item));
                    }
                    let push_result = assembly
                        .as_mut()
                        .unwrap()
                        .push(&fragment, cache.chunk_size() as usize);
                    match push_result {
                        Ok(Some(data)) => {
                            assembly = None;
                            remove_in_flight(&mut in_flight, idx);
                            let len = data.len() as u64;
                            let cache_ref = cache.clone();
                            writes.spawn(async move {
                                let res = cache_ref.complete_chunk(idx, data).await;
                                (idx, len, res)
                            });
                        }
                        Ok(None) => {}
                        Err(err) => {
                            assembly = None;
                            remove_in_flight(&mut in_flight, idx);
                            if let Err(msg) = cache.record_chunk_failure(idx, &err.to_string()) {
                                drain_writes(&mut writes, &cache).await?;
                                return Err(msg);
                            }
                        }
                    }
                }
                Happening::Closed(closed) if session.channel == Some(closed) => {
                    session.channel = None;
                    peer_closed = true;
                }
                Happening::PeerClosed => {
                    session.channel = None;
                    peer_closed = true;
                }
                Happening::Ice(state) => ice.observe(state, Instant::now()),
                _ => {}
            }
        }

        if let Some(reason) = cache.closed_reason() {
            writes.abort_all();
            return Err(reason);
        }

        if peer_closed {
            drain_writes(&mut writes, &cache).await?;
            if cache.is_complete() {
                break;
            }
            release_all(&mut in_flight, &cache);
            if let Some(reason) = cache.closed_reason() {
                return Err(reason);
            }
            return Ok(GuestOutcome::Disconnected(
                crate::i18n::text().stream_errors.interrupted.into(),
            ));
        }

        if cache.is_complete() && writes.is_empty() {
            verify_complete_or_wipe(&cache).await?;
            full_verified = true;
            break;
        }

        let mut sent_any = false;
        if cache.has_pending_urgent() && in_flight.iter().any(|(_, urgent)| !*urgent) {
            if session.send_request(Request::Cancel).is_err() {
                drain_writes(&mut writes, &cache).await?;
                if cache.is_complete() {
                    break;
                }
                release_all(&mut in_flight, &cache);
                return Ok(GuestOutcome::Disconnected(
                    crate::i18n::text().stream_errors.interrupted.into(),
                ));
            }
            release_all(&mut in_flight, &cache);
            assembly = None;
            sent_any = true;
        }

        while in_flight.len() < PIPELINE
            && let Some((idx, urgent)) = cache.try_next_chunk()
        {
            if session.send_request(Request::Chunk(idx)).is_err() {
                cache.release_chunk(idx);
                drain_writes(&mut writes, &cache).await?;
                if cache.is_complete() {
                    break;
                }
                release_all(&mut in_flight, &cache);
                return Ok(GuestOutcome::Disconnected(
                    crate::i18n::text().stream_errors.interrupted.into(),
                ));
            }
            if in_flight.is_empty() {
                last_progress = Instant::now();
            }
            in_flight.push_back((idx, urgent));
            sent_any = true;
        }
        if sent_any {
            deadline = session.drain(&mut happenings)?;
        }

        let now = Instant::now();
        let timed_out = !in_flight.is_empty() && now.duration_since(last_progress) >= CHUNK_TIMEOUT;
        if ice.expired(now) || !session.rtc.is_alive() || timed_out {
            drain_writes(&mut writes, &cache).await?;
            if cache.is_complete() {
                break;
            }
            release_all(&mut in_flight, &cache);
            if let Some(reason) = cache.closed_reason() {
                return Err(reason);
            }
            return Ok(GuestOutcome::Disconnected(
                crate::i18n::text().stream_errors.interrupted.into(),
            ));
        }

        let mut wait = deadline.saturating_duration_since(now);
        if let Some(left) = ice.remaining(now) {
            wait = wait.min(left);
        }
        if !in_flight.is_empty() {
            let chunk_left = CHUNK_TIMEOUT.saturating_sub(now.duration_since(last_progress));
            wait = wait.min(chunk_left);
        }

        let want_work = in_flight.len() < PIPELINE || in_flight.iter().any(|(_, urgent)| !*urgent);
        let work_ready = cache.work_notified();
        tokio::select! {
            packet = packets.recv() => {
                let Some((local, source, bytes)) = packet else {
                    drain_writes(&mut writes, &cache).await?;
                    if cache.is_complete() {
                        break;
                    }
                    release_all(&mut in_flight, &cache);
                    return Ok(GuestOutcome::Disconnected(
                        crate::i18n::text().stream_errors.interrupted.into(),
                    ));
                };
                if session.channel.is_some() {
                    peer_addr = Some(source);
                }
                if let Ok(receive) = Receive::new(Protocol::Udp, source, local, &bytes) {
                    let _ = session.rtc.handle_input(Input::Receive(Instant::now(), receive));
                }
                deadline = session.drain(&mut happenings)?;
            }
            _ = tokio::time::sleep(wait) => {
                let _ = session.rtc.handle_input(Input::Timeout(Instant::now()));
                deadline = session.drain(&mut happenings)?;
            }
            _ = work_ready, if want_work => {}
            Some(joined) = writes.join_next(), if !writes.is_empty() => {
                if let Ok((idx, len, res)) = joined {
                    match res {
                        Ok(()) => bytes_received += len,
                        Err(err) => {
                            if let Err(msg) = cache.record_chunk_failure(idx, &err.to_string()) {
                                writes.abort_all();
                                return Err(msg);
                            }
                        }
                    }
                }
            }
            _ = interval.tick() => {
                if let Some(reason) = cache.closed_reason() {
                    writes.abort_all();
                    return Err(reason);
                }
                let now = Instant::now();
                let dt = now.duration_since(prev_at).as_secs_f64().max(0.001);
                let instant_bps = ((bytes_received.saturating_sub(prev_bytes) as f64) * 8.0) / dt;
                if bytes_received > prev_bytes {
                    ewma_bps = if ewma_bps <= 1.0 {
                        instant_bps
                    } else {
                        ewma_bps * 0.65 + instant_bps * 0.35
                    };
                }
                prev_bytes = bytes_received;
                prev_at = now;
                if cache.is_complete() && writes.is_empty() && !full_verified {
                    verify_complete_or_wipe(&cache).await?;
                    full_verified = true;
                }
                let stats = cache.stats();
                let effective_link = if ewma_bps > 1.0 {
                    Some(ewma_bps as u64)
                } else {
                    link_bps
                };
                let phase = if full_verified {
                    StreamPhase::Complete
                } else {
                    StreamPhase::Streaming
                };
                let telemetry = StreamTelemetry {
                    active: true,
                    is_sender: false,
                    phase,
                    peer_addr,
                    link_bps: effective_link,
                    file_bitrate_bps: file_bitrate,
                    transfer_bps: instant_bps as u64,
                    cached_bytes: stats.cached_bytes,
                    total_bytes: stats.total_bytes,
                    buffered_ahead_bytes: stats.buffered_ahead_bytes,
                    chunks_cached: stats.chunks_cached,
                    chunks_total: stats.chunks_total,
                    advice: compute_bitrate_advice(
                        effective_link,
                        file_bitrate,
                        stats.total_bytes.saturating_sub(stats.cached_bytes),
                    ),
                    cached_ranges: stats.cached_ranges,
                };
                if events.send(StreamEvent::Telemetry { id, telemetry }).await.is_err() {
                    writes.abort_all();
                    return Ok(GuestOutcome::Ended);
                }
                if full_verified {
                    break;
                }
            }
        }
    }

    drain_writes(&mut writes, &cache).await?;
    if !full_verified {
        verify_complete_or_wipe(&cache).await?;
    }
    drop(session);

    let stats = cache.stats();
    let _ = events
        .send(StreamEvent::Telemetry {
            id,
            telemetry: StreamTelemetry {
                active: true,
                is_sender: false,
                phase: StreamPhase::Complete,
                peer_addr,
                link_bps,
                file_bitrate_bps: file_bitrate,
                transfer_bps: 0,
                cached_bytes: stats.cached_bytes,
                total_bytes: stats.total_bytes,
                buffered_ahead_bytes: stats.buffered_ahead_bytes,
                chunks_cached: stats.chunks_cached,
                chunks_total: stats.chunks_total,
                advice: BitrateAdvice::Ready,
                cached_ranges: stats.cached_ranges,
            },
        })
        .await;

    std::future::pending::<()>().await;
    Ok(GuestOutcome::Ended)
}

async fn wait_open(
    session: &mut RtcSession,
    packets: &mut mpsc::Receiver<(SocketAddr, SocketAddr, Vec<u8>)>,
    ice: &mut IceWatch,
    peer_addr: &mut Option<SocketAddr>,
    happenings: &mut Vec<Happening>,
) -> Result<(), String> {
    let deadline_at = Instant::now() + CONNECT_TIMEOUT;
    let mut rtc_deadline = session.drain(happenings)?;
    loop {
        for happening in happenings.drain(..) {
            match happening {
                Happening::Opened(opened) => {
                    session.channel = Some(opened);
                    return Ok(());
                }
                Happening::Ice(state) => ice.observe(state, Instant::now()),
                Happening::Closed(_) | Happening::PeerClosed => {
                    return Err(crate::i18n::text().stream_errors.guest_nat.into());
                }
                Happening::Data(_, _) => {}
            }
        }
        let now = Instant::now();
        if now >= deadline_at || ice.expired(now) || !session.rtc.is_alive() {
            return Err(crate::i18n::text().stream_errors.guest_nat.into());
        }
        let wait = rtc_deadline
            .saturating_duration_since(now)
            .min(deadline_at.saturating_duration_since(now));
        tokio::select! {
            packet = packets.recv() => {
                let Some((local, source, bytes)) = packet else {
                    return Err(crate::i18n::text().stream_errors.guest_nat.into());
                };
                *peer_addr = Some(source);
                if let Ok(receive) = Receive::new(Protocol::Udp, source, local, &bytes) {
                    session
                        .rtc
                        .handle_input(Input::Receive(Instant::now(), receive))
                        .map_err(|_| crate::i18n::text().stream_errors.guest_nat.to_owned())?;
                }
                rtc_deadline = session.drain(happenings)?;
            }
            _ = tokio::time::sleep(wait) => {
                session
                    .rtc
                    .handle_input(Input::Timeout(Instant::now()))
                    .map_err(|_| crate::i18n::text().stream_errors.guest_nat.to_owned())?;
                rtc_deadline = session.drain(happenings)?;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn fetch_item(
    session: &mut RtcSession,
    packets: &mut mpsc::Receiver<(SocketAddr, SocketAddr, Vec<u8>)>,
    ice: &mut IceWatch,
    peer_addr: &mut Option<SocketAddr>,
    happenings: &mut Vec<Happening>,
    request: Request,
    item: Item,
    max_bytes: usize,
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    session.send_request(request)?;
    let mut assembly = Assembly::new(item);
    let deadline_at = Instant::now() + timeout;
    let mut rtc_deadline = session.drain(happenings)?;
    loop {
        for happening in happenings.drain(..) {
            match happening {
                Happening::Data(from, bytes) if session.channel == Some(from) => {
                    let fragment = datachannel::decode(&bytes).map_err(|e| e.to_string())?;
                    if fragment.item != item {
                        continue;
                    }
                    if !fragment.ok {
                        return Err(crate::i18n::text().stream_errors.interrupted.into());
                    }
                    if let Some(done) = assembly
                        .push(&fragment, max_bytes)
                        .map_err(|e| e.to_string())?
                    {
                        return Ok(done);
                    }
                }
                Happening::Closed(closed) if session.channel == Some(closed) => {
                    session.channel = None;
                    return Err(crate::i18n::text().stream_errors.interrupted.into());
                }
                Happening::PeerClosed => {
                    session.channel = None;
                    return Err(crate::i18n::text().stream_errors.interrupted.into());
                }
                Happening::Ice(state) => ice.observe(state, Instant::now()),
                _ => {}
            }
        }
        let now = Instant::now();
        if now >= deadline_at {
            return Err(crate::i18n::text().stream_errors.table_timeout.into());
        }
        if ice.expired(now) || !session.rtc.is_alive() {
            return Err(crate::i18n::text().stream_errors.interrupted.into());
        }
        let wait = rtc_deadline
            .saturating_duration_since(now)
            .min(deadline_at.saturating_duration_since(now));
        tokio::select! {
            packet = packets.recv() => {
                let Some((local, source, bytes)) = packet else {
                    return Err(crate::i18n::text().stream_errors.interrupted.into());
                };
                *peer_addr = Some(source);
                if let Ok(receive) = Receive::new(Protocol::Udp, source, local, &bytes) {
                    session
                        .rtc
                        .handle_input(Input::Receive(Instant::now(), receive))
                        .map_err(|_| crate::i18n::text().stream_errors.interrupted.to_owned())?;
                }
                rtc_deadline = session.drain(happenings)?;
            }
            _ = tokio::time::sleep(wait) => {
                session
                    .rtc
                    .handle_input(Input::Timeout(Instant::now()))
                    .map_err(|_| crate::i18n::text().stream_errors.interrupted.to_owned())?;
                rtc_deadline = session.drain(happenings)?;
            }
        }
    }
}

fn remove_in_flight(in_flight: &mut VecDeque<(u32, bool)>, idx: u32) {
    if let Some(pos) = in_flight.iter().position(|(i, _)| *i == idx) {
        in_flight.remove(pos);
    }
}

fn release_all(in_flight: &mut VecDeque<(u32, bool)>, cache: &ChunkCache) {
    for (idx, _) in in_flight.drain(..) {
        cache.release_chunk(idx);
    }
}

async fn drain_writes(
    writes: &mut JoinSet<(u32, u64, io::Result<()>)>,
    cache: &ChunkCache,
) -> Result<(), String> {
    while let Some(joined) = writes.join_next().await {
        if let Ok((idx, _, Err(err))) = joined
            && let Err(msg) = cache.record_chunk_failure(idx, &err.to_string())
        {
            writes.abort_all();
            return Err(msg);
        }
    }
    Ok(())
}

async fn verify_complete_or_wipe(cache: &ChunkCache) -> Result<(), String> {
    match cache.verify_full_file_hash().await {
        Ok(true) => Ok(()),
        Ok(false) => {
            cache.close_with_error(crate::i18n::text().stream_errors.hash_mismatch.into());
            cache.wipe_cache().await;
            Err(crate::i18n::text().stream_errors.content_mismatch.into())
        }
        Err(err) => {
            cache.close_with_error((crate::i18n::text().stream_errors.cache_verify)(
                &err.to_string(),
            ));
            Err((crate::i18n::text().stream_errors.integrity_failed)(
                &err.to_string(),
            ))
        }
    }
}
