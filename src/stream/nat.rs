use rand::Rng;
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6, UdpSocket},
    sync::Arc,
    time::{Duration, Instant},
};
use str0m::{Candidate, Event, IceConnectionState, Output, Rtc, channel::ChannelId};
use sync2gether_core::datachannel;
use tokio::{
    net::{UdpSocket as AsyncUdpSocket, lookup_host},
    sync::mpsc,
    task::{JoinHandle, JoinSet},
};

pub const DEFAULT_STUN_SERVERS: &[&str] = &["stun.cloudflare.com:3478", "stun.l.google.com:19302"];
pub const MAX_CANDIDATES: usize = 16;
pub(crate) const MAX_WINDOW: usize = 8 * 1024 * 1024;
const ICE_GRACE: Duration = Duration::from_secs(15);
const STUN_MAGIC: u32 = 0x2112_A442;
const STUN_BINDING_REQUEST: u16 = 0x0001;
const STUN_BINDING_RESPONSE: u16 = 0x0101;
const STUN_BINDING_ERROR: u16 = 0x0111;
const ATTR_MAPPED_ADDRESS: u16 = 0x0001;
const ATTR_XOR_MAPPED_ADDRESS: u16 = 0x0020;
const STUN_LOOKUP_MS: u64 = 1_000;
const STUN_RETRY_MS: [u64; 4] = [0, 300, 700, 1_300];
const STUN_BUDGET_MS: u64 = 2_200;

fn normalize_for_socket(local: SocketAddr, remote: SocketAddr) -> Option<SocketAddr> {
    match (local, remote) {
        (SocketAddr::V6(_), SocketAddr::V4(v4)) => Some(SocketAddr::V6(SocketAddrV6::new(
            v4.ip().to_ipv6_mapped(),
            v4.port(),
            0,
            0,
        ))),
        (SocketAddr::V4(_), SocketAddr::V6(v6)) => v6
            .ip()
            .to_ipv4_mapped()
            .map(|ip| SocketAddr::V4(SocketAddrV4::new(ip, v6.port()))),
        (_, other) => Some(other),
    }
}

fn build_stun_request(tx_id: [u8; 12]) -> [u8; 20] {
    let mut buf = [0u8; 20];
    buf[0..2].copy_from_slice(&STUN_BINDING_REQUEST.to_be_bytes());
    buf[2..4].copy_from_slice(&0u16.to_be_bytes());
    buf[4..8].copy_from_slice(&STUN_MAGIC.to_be_bytes());
    buf[8..20].copy_from_slice(&tx_id);
    buf
}

pub fn parse_stun_response(packet: &[u8], expected_tx: &[u8; 12]) -> Option<SocketAddr> {
    if packet.len() < 20 {
        return None;
    }
    let msg_type = u16::from_be_bytes([packet[0], packet[1]]);
    let msg_len = u16::from_be_bytes([packet[2], packet[3]]) as usize;
    let magic = u32::from_be_bytes([packet[4], packet[5], packet[6], packet[7]]);
    if msg_type == STUN_BINDING_ERROR
        || msg_type != STUN_BINDING_RESPONSE
        || magic != STUN_MAGIC
        || !msg_len.is_multiple_of(4)
        || &packet[8..20] != expected_tx
        || packet.len() < 20 + msg_len
    {
        return None;
    }
    let mut pos = 20;
    let end = 20 + msg_len;
    let mut fallback = None;
    while pos + 4 <= end {
        let attr_type = u16::from_be_bytes([packet[pos], packet[pos + 1]]);
        let attr_len = u16::from_be_bytes([packet[pos + 2], packet[pos + 3]]) as usize;
        pos += 4;
        if pos + attr_len > end {
            break;
        }
        let val = &packet[pos..pos + attr_len];
        if attr_type == ATTR_XOR_MAPPED_ADDRESS
            && let Some(addr) = parse_xor_mapped(val, expected_tx)
        {
            return Some(addr);
        }
        if attr_type == ATTR_MAPPED_ADDRESS
            && let Some(addr) = parse_mapped(val)
        {
            fallback = Some(addr);
        }
        pos += (attr_len + 3) & !3;
    }
    fallback
}

fn parse_xor_mapped(val: &[u8], tx_id: &[u8; 12]) -> Option<SocketAddr> {
    if val.len() < 8 {
        return None;
    }
    let family = val[1];
    let xport = u16::from_be_bytes([val[2], val[3]]) ^ ((STUN_MAGIC >> 16) as u16);
    match family {
        0x01 if val.len() >= 8 => {
            let magic = STUN_MAGIC.to_be_bytes();
            let ip = Ipv4Addr::new(
                val[4] ^ magic[0],
                val[5] ^ magic[1],
                val[6] ^ magic[2],
                val[7] ^ magic[3],
            );
            Some(SocketAddr::V4(SocketAddrV4::new(ip, xport)))
        }
        0x02 if val.len() >= 20 => {
            let mut mask = [0u8; 16];
            mask[0..4].copy_from_slice(&STUN_MAGIC.to_be_bytes());
            mask[4..16].copy_from_slice(tx_id);
            let mut octets = [0u8; 16];
            for i in 0..16 {
                octets[i] = val[4 + i] ^ mask[i];
            }
            Some(SocketAddr::V6(SocketAddrV6::new(
                Ipv6Addr::from(octets),
                xport,
                0,
                0,
            )))
        }
        _ => None,
    }
}

fn parse_mapped(val: &[u8]) -> Option<SocketAddr> {
    if val.len() < 8 {
        return None;
    }
    let family = val[1];
    let port = u16::from_be_bytes([val[2], val[3]]);
    match family {
        0x01 if val.len() >= 8 => Some(SocketAddr::V4(SocketAddrV4::new(
            Ipv4Addr::new(val[4], val[5], val[6], val[7]),
            port,
        ))),
        0x02 if val.len() >= 20 => {
            let mut octets = [0u8; 16];
            octets.copy_from_slice(&val[4..20]);
            Some(SocketAddr::V6(SocketAddrV6::new(
                Ipv6Addr::from(octets),
                port,
                0,
                0,
            )))
        }
        _ => None,
    }
}

async fn resolve_stun_targets(local: SocketAddr, servers: &[&str]) -> Vec<SocketAddr> {
    let mut pending = tokio::task::JoinSet::new();
    for server in servers.iter().map(|server| server.to_string()) {
        pending.spawn(async move {
            tokio::time::timeout(
                Duration::from_millis(STUN_LOOKUP_MS),
                lookup_host(server.as_str()),
            )
            .await
            .ok()
            .and_then(Result::ok)
            .map(|addrs| addrs.collect::<Vec<_>>())
            .unwrap_or_default()
        });
    }
    let mut targets = Vec::new();
    while let Some(joined) = pending.join_next().await {
        let Ok(addrs) = joined else {
            continue;
        };
        for addr in addrs {
            if let Some(target) = normalize_for_socket(local, addr)
                && stun_target_fits(local, target)
                && !targets.contains(&target)
            {
                targets.push(target);
            }
        }
    }
    targets
}

fn stun_target_fits(local: SocketAddr, target: SocketAddr) -> bool {
    target.is_ipv4() || local.is_ipv6()
}

pub(crate) async fn stun_discover(socket: &UdpSocket, servers: &[&str]) -> Option<SocketAddr> {
    let cloned = socket.try_clone().ok()?;
    let local = cloned.local_addr().ok()?;
    let async_sock = tokio::net::UdpSocket::from_std(cloned).ok()?;
    let targets = resolve_stun_targets(local, servers).await;
    if targets.is_empty() {
        return None;
    }
    let mut tx_id = [0u8; 12];
    rand::rng().fill_bytes(&mut tx_id);
    let request = build_stun_request(tx_id);
    let start = tokio::time::Instant::now();
    let deadline = start + Duration::from_millis(STUN_BUDGET_MS);
    let mut buf = [0u8; 512];

    for (attempt, &offset) in STUN_RETRY_MS.iter().enumerate() {
        tokio::time::sleep_until(start + Duration::from_millis(offset)).await;
        for &target in &targets {
            let _ = async_sock.send_to(&request, target).await;
        }
        let window_end = STUN_RETRY_MS
            .get(attempt + 1)
            .map(|&next| start + Duration::from_millis(next))
            .unwrap_or(deadline)
            .min(deadline);
        while tokio::time::Instant::now() < window_end {
            let Ok(received) =
                tokio::time::timeout_at(window_end, async_sock.recv_from(&mut buf)).await
            else {
                break;
            };
            let Ok((size, source)) = received else {
                return None;
            };
            if !targets.contains(&source) {
                continue;
            }
            if let Some(mapped) = parse_stun_response(&buf[..size], &tx_id) {
                return Some(mapped);
            }
        }
        if tokio::time::Instant::now() >= deadline {
            break;
        }
    }
    None
}

pub(crate) enum Happening {
    Opened(ChannelId),
    Data(ChannelId, Vec<u8>),
    Closed(ChannelId),
    PeerClosed,
    Ice(IceConnectionState),
}

#[derive(Default)]
pub(crate) struct IceWatch {
    interrupted: Option<Instant>,
}

impl IceWatch {
    pub(crate) fn observe(&mut self, state: IceConnectionState, now: Instant) {
        match state {
            IceConnectionState::Disconnected => {
                self.interrupted.get_or_insert(now);
            }
            IceConnectionState::Connected | IceConnectionState::Completed => {
                self.interrupted = None;
            }
            _ => {}
        }
    }

    pub(crate) fn interrupted(&self) -> bool {
        self.interrupted.is_some()
    }

    pub(crate) fn remaining(&self, now: Instant) -> Option<Duration> {
        self.interrupted
            .map(|at| ICE_GRACE.saturating_sub(now.duration_since(at)))
    }

    pub(crate) fn expired(&self, now: Instant) -> bool {
        self.remaining(now) == Some(Duration::ZERO)
    }
}

pub(crate) struct AbortOnDrop(Vec<JoinHandle<()>>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        for task in &self.0 {
            task.abort();
        }
    }
}

fn usable_address(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !v4.is_loopback() && !v4.is_unspecified() && !v4.is_multicast() && !v4.is_link_local()
        }
        IpAddr::V6(v6) => {
            !v6.is_loopback()
                && !v6.is_unspecified()
                && !v6.is_multicast()
                && (v6.segments()[0] & 0xffc0) != 0xfe80
        }
    }
}

fn local_addresses(allow_loopback: bool) -> Vec<IpAddr> {
    let mut out: Vec<IpAddr> = if_addrs::get_if_addrs()
        .map(|interfaces| {
            interfaces
                .into_iter()
                .map(|iface| iface.ip())
                .filter(usable_address)
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out.dedup();
    let loopback = IpAddr::V4(Ipv4Addr::LOCALHOST);
    if !allow_loopback && !out.is_empty() {
        out.truncate(MAX_CANDIDATES);
        return out;
    }
    out.retain(|ip| *ip != loopback);
    out.truncate(MAX_CANDIDATES.saturating_sub(1));
    out.push(loopback);
    out
}

fn bind_sockets(allow_loopback: bool) -> Vec<(UdpSocket, SocketAddr)> {
    let mut bound = Vec::new();
    for ip in local_addresses(allow_loopback) {
        let Ok(socket) = UdpSocket::bind(SocketAddr::new(ip, 0)) else {
            continue;
        };
        if socket.set_nonblocking(true).is_err() {
            continue;
        }
        let Ok(local) = socket.local_addr() else {
            continue;
        };
        bound.push((socket, local));
    }
    bound
}

pub(crate) async fn bind_rtc(
    stun: bool,
    allow_loopback: bool,
) -> Result<(Rtc, HashMap<SocketAddr, Arc<AsyncUdpSocket>>), String> {
    let bound = bind_sockets(allow_loopback);
    if bound.is_empty() {
        return Err(crate::i18n::text().stream_errors.no_udp_port.into());
    }
    let mut discovery = JoinSet::new();
    for (socket, local) in bound {
        let asking = stun && !local.ip().is_loopback();
        discovery.spawn(async move {
            let reflexive = if asking {
                stun_discover(&socket, DEFAULT_STUN_SERVERS).await
            } else {
                None
            };
            (socket, local, reflexive)
        });
    }
    let mut rtc = Rtc::builder()
        .set_sctp_max_buffered_amount(MAX_WINDOW)
        .build(Instant::now());
    let mut sockets = HashMap::new();
    let mut ignored = Vec::new();
    while let Some(joined) = discovery.join_next().await {
        let Ok((socket, local, reflexive)) = joined else {
            continue;
        };
        let socket = AsyncUdpSocket::from_std(socket).map_err(|e| e.to_string())?;
        sockets.insert(local, Arc::new(socket));
        if let Ok(candidate) = Candidate::host(local, "udp") {
            rtc.add_local_candidate(candidate);
            drain_rtc(&mut rtc, &sockets, &mut ignored)?;
        }
        if let Some(mapped) =
            reflexive.filter(|mapped| *mapped != local && mapped.is_ipv4() == local.is_ipv4())
            && let Ok(candidate) = Candidate::server_reflexive(mapped, local, "udp")
        {
            rtc.add_local_candidate(candidate);
            drain_rtc(&mut rtc, &sockets, &mut ignored)?;
        }
    }
    Ok((rtc, sockets))
}

pub(crate) fn drain_rtc(
    rtc: &mut Rtc,
    sockets: &HashMap<SocketAddr, Arc<AsyncUdpSocket>>,
    happenings: &mut Vec<Happening>,
) -> Result<Instant, String> {
    loop {
        match rtc.poll_output() {
            Ok(Output::Timeout(at)) => return Ok(at),
            Ok(Output::Transmit(transmit)) => {
                if let Some(socket) = sockets.get(&transmit.source) {
                    let _ = socket.try_send_to(&transmit.contents, transmit.destination);
                }
            }
            Ok(Output::Event(event)) => match event {
                Event::ChannelOpen(id, label) if label == datachannel::LABEL => {
                    happenings.push(Happening::Opened(id))
                }
                Event::ChannelData(data) if data.binary => {
                    happenings.push(Happening::Data(data.id, data.data))
                }
                Event::ChannelClose(id) => happenings.push(Happening::Closed(id)),
                Event::Closed => happenings.push(Happening::PeerClosed),
                Event::IceConnectionStateChange(state) => happenings.push(Happening::Ice(state)),
                _ => {}
            },
            Err(_) => return Err("A conexão direta de streaming falhou.".into()),
        }
    }
}

pub(crate) fn close_rtc_channel(
    rtc: &mut Rtc,
    sockets: &HashMap<SocketAddr, Arc<AsyncUdpSocket>>,
    channel: Option<ChannelId>,
) {
    if !rtc.is_alive() {
        return;
    }
    if let Some(id) = channel {
        rtc.direct_api().close_data_channel(id);
    }
    let _ = rtc.close();
    while let Ok(output) = rtc.poll_output() {
        match output {
            Output::Transmit(transmit) => {
                if let Some(socket) = sockets.get(&transmit.source) {
                    let _ = socket.try_send_to(&transmit.contents, transmit.destination);
                }
            }
            Output::Timeout(_) => break,
            Output::Event(_) => {}
        }
    }
}

pub(crate) fn spawn_udp_readers(
    sockets: &HashMap<SocketAddr, Arc<AsyncUdpSocket>>,
) -> (
    mpsc::Receiver<(SocketAddr, SocketAddr, Vec<u8>)>,
    AbortOnDrop,
) {
    let (packets_tx, packets) = mpsc::channel::<(SocketAddr, SocketAddr, Vec<u8>)>(256);
    let mut readers = Vec::new();
    for (local, socket) in sockets {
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
    (packets, AbortOnDrop(readers))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ipv4_and_ipv6_xor_mapped_stun_responses() {
        let tx_id = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        let port: u16 = 54321;
        let ip = Ipv4Addr::new(203, 0, 113, 42);
        let magic = STUN_MAGIC.to_be_bytes();
        let xport = port ^ ((STUN_MAGIC >> 16) as u16);

        let mut packet = Vec::new();
        packet.extend_from_slice(&STUN_BINDING_RESPONSE.to_be_bytes());
        packet.extend_from_slice(&12u16.to_be_bytes());
        packet.extend_from_slice(&magic);
        packet.extend_from_slice(&tx_id);
        packet.extend_from_slice(&ATTR_XOR_MAPPED_ADDRESS.to_be_bytes());
        packet.extend_from_slice(&8u16.to_be_bytes());
        packet.push(0);
        packet.push(0x01);
        packet.extend_from_slice(&xport.to_be_bytes());
        let octets = ip.octets();
        for i in 0..4 {
            packet.push(octets[i] ^ magic[i]);
        }

        assert_eq!(
            parse_stun_response(&packet, &tx_id),
            Some(SocketAddr::V4(SocketAddrV4::new(ip, port)))
        );
        assert!(parse_stun_response(&packet, &[0u8; 12]).is_none());
    }

    fn stun_response(msg_type: u16, msg_len: u16, tx_id: &[u8; 12]) -> Vec<u8> {
        let magic = STUN_MAGIC.to_be_bytes();
        let ip = Ipv4Addr::new(198, 51, 100, 7);
        let port: u16 = 5_000;
        let mut packet = Vec::new();
        packet.extend_from_slice(&msg_type.to_be_bytes());
        packet.extend_from_slice(&msg_len.to_be_bytes());
        packet.extend_from_slice(&magic);
        packet.extend_from_slice(tx_id);
        packet.extend_from_slice(&ATTR_XOR_MAPPED_ADDRESS.to_be_bytes());
        packet.extend_from_slice(&8u16.to_be_bytes());
        packet.push(0);
        packet.push(0x01);
        packet.extend_from_slice(&(port ^ ((STUN_MAGIC >> 16) as u16)).to_be_bytes());
        let octets = ip.octets();
        for i in 0..4 {
            packet.push(octets[i] ^ magic[i]);
        }
        packet
    }

    #[test]
    fn rejects_stun_error_responses_and_unaligned_message_lengths() {
        let tx_id = [7u8; 12];
        let expected = Some(SocketAddr::V4(SocketAddrV4::new(
            Ipv4Addr::new(198, 51, 100, 7),
            5_000,
        )));
        assert_eq!(
            parse_stun_response(&stun_response(STUN_BINDING_RESPONSE, 12, &tx_id), &tx_id),
            expected
        );
        assert_eq!(
            parse_stun_response(&stun_response(STUN_BINDING_ERROR, 12, &tx_id), &tx_id),
            None
        );
        assert_eq!(
            parse_stun_response(&stun_response(STUN_BINDING_RESPONSE, 6, &tx_id), &tx_id),
            None
        );
        assert_eq!(
            parse_stun_response(
                &stun_response(STUN_BINDING_RESPONSE, 12, &tx_id),
                &[0u8; 12]
            ),
            None
        );
    }

    #[test]
    fn only_private_and_public_unicast_addresses_become_candidates() {
        assert!(usable_address(&IpAddr::V4(Ipv4Addr::new(192, 168, 0, 10))));
        assert!(usable_address(&IpAddr::V6("2001:db8::1".parse().unwrap())));
        assert!(!usable_address(&IpAddr::V4(Ipv4Addr::LOCALHOST)));
        assert!(!usable_address(&IpAddr::V4(Ipv4Addr::UNSPECIFIED)));
        assert!(!usable_address(&IpAddr::V4(Ipv4Addr::new(224, 0, 0, 1))));
        assert!(!usable_address(&IpAddr::V4(Ipv4Addr::new(169, 254, 3, 4))));
        assert!(!usable_address(&IpAddr::V6("fe80::1".parse().unwrap())));
        assert!(!usable_address(&IpAddr::V6("::1".parse().unwrap())));
        assert!(!usable_address(&IpAddr::V6("ff02::1".parse().unwrap())));
        assert!(!usable_address(&IpAddr::V6("::".parse().unwrap())));
    }

    #[test]
    fn loopback_is_kept_when_the_offer_allows_it() {
        let local = local_addresses(true);
        assert_eq!(local.last(), Some(&IpAddr::V4(Ipv4Addr::LOCALHOST)));
        assert!(local.len() <= MAX_CANDIDATES);
        let strict = local_addresses(false);
        assert_eq!(
            strict.contains(&IpAddr::V4(Ipv4Addr::LOCALHOST)),
            local.len() == 1
        );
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
        assert_eq!(
            ice.remaining(start + Duration::from_secs(2)),
            Some(ICE_GRACE - Duration::from_secs(2)),
            "verificar de novo não é recuperar a conexão"
        );
        assert!(ice.interrupted());
        assert!(ice.expired(start + ICE_GRACE));
        assert!(!ice.expired(start + ICE_GRACE - Duration::from_millis(1)));

        let mut completed = IceWatch::default();
        completed.observe(IceConnectionState::Disconnected, start);
        completed.observe(
            IceConnectionState::Completed,
            start + Duration::from_secs(1),
        );
        assert!(!completed.interrupted());
        assert_eq!(completed.remaining(start + Duration::from_secs(400)), None);
        assert!(!completed.expired(start + Duration::from_secs(400)));

        let mut connected = IceWatch::default();
        connected.observe(IceConnectionState::Disconnected, start);
        connected.observe(
            IceConnectionState::Connected,
            start + Duration::from_secs(1),
        );
        assert!(!connected.interrupted());
        assert!(!connected.expired(start + Duration::from_secs(400)));
    }
}
