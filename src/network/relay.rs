use super::Event;
use crate::protocol::Message;
use rustls::pki_types::{CertificateDer, ServerName};
use std::{
    collections::HashMap,
    io::{self, Cursor},
    net::{IpAddr, Ipv6Addr, SocketAddr},
    pin::Pin,
    sync::{Arc, OnceLock},
    task::{Context, Poll},
    time::{Duration, Instant},
};
pub use sync2gether_core::{
    code::Code,
    link::{
        GuestEvent, GuestFatal, GuestLink, HostEvent, HostFatal, HostLink, MAX_WRONG_CODES,
        RETRY_MS, SocketCommand,
    },
};
use sync2gether_relay as wire;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf},
    net::TcpStream,
    sync::mpsc,
    task::JoinHandle,
    time::{MissedTickBehavior, interval, timeout},
};
use tokio_rustls::TlsConnector;

pub const DEFAULT_RELAY: &str = "relay.pedrosales.dev:7843";
pub const DEFAULT_WEB_URL: &str = "https://sync2gether.pedrosales.dev";
const CONNECT: Duration = Duration::from_secs(5);
const TICK: Duration = Duration::from_millis(100);
const FAREWELL_FLUSH: Duration = Duration::from_millis(500);

#[derive(Clone)]
pub struct ClientTls(Arc<rustls::ClientConfig>);

impl ClientTls {
    pub fn webpki() -> Self {
        Self(default_tls_config())
    }

    pub fn from_roots(roots: rustls::RootCertStore) -> io::Result<Self> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?
            .with_root_certificates(roots)
            .with_no_client_auth();
        Ok(Self(Arc::new(config)))
    }

    pub fn from_pem(ca_pem: &[u8]) -> io::Result<Self> {
        let mut reader = Cursor::new(ca_pem);
        let certs: Vec<CertificateDer<'static>> = rustls_pemfile::certs(&mut reader)
            .collect::<Result<_, _>>()
            .map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    (crate::i18n::text().errors.invalid_ca)(&error.to_string()),
                )
            })?;
        if certs.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                crate::i18n::text().errors.no_ca_found,
            ));
        }
        let mut roots = rustls::RootCertStore::empty();
        let (added, _) = roots.add_parsable_certificates(certs);
        if added == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                crate::i18n::text().errors.no_valid_ca,
            ));
        }
        Self::from_roots(roots)
    }
}

impl Default for ClientTls {
    fn default() -> Self {
        Self::webpki()
    }
}

fn default_tls_config() -> Arc<rustls::ClientConfig> {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let mut roots = rustls::RootCertStore::empty();
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            Arc::new(
                rustls::ClientConfig::builder_with_provider(provider)
                    .with_safe_default_protocol_versions()
                    .expect("versões TLS padrão")
                    .with_root_certificates(roots)
                    .with_no_client_auth(),
            )
        })
        .clone()
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Endpoint {
    host: String,
    port: u16,
    tls: bool,
    scheme: Option<&'static str>,
}

impl Endpoint {
    fn parse(input: &str) -> Result<Self, String> {
        let input = input.trim();
        let invalid = || crate::i18n::text().errors.relay_format.to_owned();
        let (scheme, rest) = match input.split_once("://") {
            Some((scheme, rest)) => {
                let scheme = if scheme.eq_ignore_ascii_case("tls") {
                    "tls"
                } else if scheme.eq_ignore_ascii_case("tcp") {
                    "tcp"
                } else {
                    return Err(invalid());
                };
                (Some(scheme), rest)
            }
            None => (None, input),
        };
        let (host, port, is_ip) = if let Ok(addr) = rest.parse::<SocketAddr>() {
            if addr.port() == 0 {
                return Err(invalid());
            }
            (addr.ip().to_string(), addr.port(), true)
        } else if let Ok(ip) = rest.parse::<IpAddr>() {
            (ip.to_string(), wire::PORT, true)
        } else if let Some(inner) = rest.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let ip = inner.parse::<Ipv6Addr>().map_err(|_| invalid())?;
            (ip.to_string(), wire::PORT, true)
        } else {
            let (host, port) = match rest.rsplit_once(':') {
                Some((host, port)) => (
                    host,
                    port.parse::<u16>()
                        .ok()
                        .filter(|port| *port != 0)
                        .ok_or_else(invalid)?,
                ),
                None => (rest, wire::PORT),
            };
            if host.is_empty()
                || host.len() > 253
                || host.starts_with(['.', '-'])
                || !host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
                || ServerName::try_from(host.to_owned()).is_err()
            {
                return Err(invalid());
            }
            (host.to_owned(), port, false)
        };
        let is_localhost = host.trim_end_matches('.').eq_ignore_ascii_case("localhost");
        let tls = match scheme {
            Some("tls") => true,
            Some("tcp") => false,
            _ => !is_ip && !is_localhost,
        };
        Ok(Self {
            host,
            port,
            tls,
            scheme,
        })
    }

    fn authority(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    fn canonical(&self) -> String {
        let authority = self.authority();
        match self.scheme {
            Some(scheme) => format!("{scheme}://{authority}"),
            None => authority,
        }
    }

    fn server_name(&self) -> io::Result<ServerName<'static>> {
        ServerName::try_from(self.host.clone()).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                crate::i18n::text().errors.invalid_tls_name,
            )
        })
    }
}

pub fn relay_address(input: &str) -> Result<String, String> {
    Endpoint::parse(input).map(|endpoint| endpoint.canonical())
}

enum RelayStream {
    Plain(TcpStream),
    Tls(Box<tokio_rustls::client::TlsStream<TcpStream>>),
}

impl AsyncRead for RelayStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match &mut *self {
            Self::Plain(stream) => Pin::new(stream).poll_read(cx, buf),
            Self::Tls(stream) => Pin::new(stream).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for RelayStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match &mut *self {
            Self::Plain(stream) => Pin::new(stream).poll_write(cx, buf),
            Self::Tls(stream) => Pin::new(stream).poll_write(cx, buf),
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut *self {
            Self::Plain(stream) => Pin::new(stream).poll_flush(cx),
            Self::Tls(stream) => Pin::new(stream).poll_flush(cx),
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut *self {
            Self::Plain(stream) => Pin::new(stream).poll_shutdown(cx),
            Self::Tls(stream) => Pin::new(stream).poll_shutdown(cx),
        }
    }
}

enum ConnectError {
    Certificate,
    Transient,
}

fn is_certificate_error(error: &io::Error) -> bool {
    let mut current: Option<&(dyn std::error::Error + 'static)> = error
        .get_ref()
        .map(|err| err as &(dyn std::error::Error + 'static));
    while let Some(err) = current {
        if matches!(
            err.downcast_ref::<rustls::Error>(),
            Some(rustls::Error::InvalidCertificate(_))
        ) {
            return true;
        }
        current = err.source();
    }
    false
}

async fn connect(endpoint: &Endpoint, tls: &ClientTls) -> Result<RelayStream, ConnectError> {
    let addr = endpoint.authority();
    let stream = timeout(CONNECT, TcpStream::connect(&addr))
        .await
        .map_err(|_| ConnectError::Transient)?
        .map_err(|_| ConnectError::Transient)?;
    let _ = stream.set_nodelay(true);
    if !endpoint.tls {
        return Ok(RelayStream::Plain(stream));
    }
    let name = endpoint
        .server_name()
        .map_err(|_| ConnectError::Certificate)?;
    let connector = TlsConnector::from(tls.0.clone());
    match timeout(CONNECT, connector.connect(name, stream)).await {
        Ok(Ok(stream)) => Ok(RelayStream::Tls(Box::new(stream))),
        Ok(Err(error)) if is_certificate_error(&error) => Err(ConnectError::Certificate),
        Ok(Err(_)) | Err(_) => Err(ConnectError::Transient),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SockKey {
    Control(u64),
    Accept(u64),
    Guest(u64),
}

enum SockEvent {
    Open(SockKey, mpsc::UnboundedSender<Vec<u8>>),
    Data(SockKey, Vec<u8>),
    TlsError(SockKey),
    Failed(SockKey),
    Closed(SockKey),
}

#[derive(Default)]
struct Sockets {
    senders: HashMap<SockKey, mpsc::UnboundedSender<Vec<u8>>>,
    tasks: HashMap<SockKey, JoinHandle<()>>,
}

impl Sockets {
    fn spawn(
        &mut self,
        key: SockKey,
        endpoint: Endpoint,
        tls: ClientTls,
        events: mpsc::UnboundedSender<SockEvent>,
    ) {
        self.abort(key);
        let handle = tokio::spawn(async move {
            let stream = match connect(&endpoint, &tls).await {
                Ok(stream) => stream,
                Err(ConnectError::Certificate) => {
                    let _ = events.send(SockEvent::TlsError(key));
                    return;
                }
                Err(ConnectError::Transient) => {
                    let _ = events.send(SockEvent::Failed(key));
                    return;
                }
            };
            let (mut reader, mut writer) = tokio::io::split(stream);
            let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Vec<u8>>();
            if events.send(SockEvent::Open(key, out_tx)).is_err() {
                return;
            }
            let mut buf = [0u8; 16 * 1024];
            loop {
                tokio::select! {
                    biased;
                    out = out_rx.recv() => match out {
                        Some(bytes) => {
                            if writer.write_all(&bytes).await.is_err()
                                || writer.flush().await.is_err()
                            {
                                break;
                            }
                        }
                        None => {
                            let _ = writer.shutdown().await;
                            break;
                        }
                    },
                    read = reader.read(&mut buf) => match read {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if events.send(SockEvent::Data(key, buf[..n].to_vec())).is_err() {
                                break;
                            }
                        }
                    }
                }
            }
            let _ = events.send(SockEvent::Closed(key));
        });
        self.tasks.insert(key, handle);
    }

    fn send(&self, key: SockKey, bytes: Vec<u8>) {
        if !bytes.is_empty()
            && let Some(tx) = self.senders.get(&key)
        {
            let _ = tx.send(bytes);
        }
    }

    fn close_graceful(&mut self, key: SockKey) -> Option<JoinHandle<()>> {
        self.senders.remove(&key);
        self.tasks.remove(&key)
    }

    fn finish(&mut self, key: SockKey) {
        self.senders.remove(&key);
        self.tasks.remove(&key);
    }

    fn abort(&mut self, key: SockKey) {
        self.senders.remove(&key);
        if let Some(handle) = self.tasks.remove(&key) {
            handle.abort();
        }
    }
}

impl Drop for Sockets {
    fn drop(&mut self) {
        self.senders.clear();
        for (_, handle) in self.tasks.drain() {
            handle.abort();
        }
    }
}

fn elapsed_ms(origin: Instant) -> f64 {
    origin.elapsed().as_secs_f64() * 1000.0
}

async fn wait_farewell(key: SockKey, sock_rx: &mut mpsc::UnboundedReceiver<SockEvent>) {
    let _ = timeout(crate::network::FAREWELL, async {
        while let Some(ev) = sock_rx.recv().await {
            if matches!(ev, SockEvent::Closed(k) | SockEvent::Failed(k) if k == key) {
                break;
            }
        }
    })
    .await;
}

fn guest_fatal_text(fatal: GuestFatal) -> String {
    let e = &crate::i18n::text().errors;
    match fatal {
        GuestFatal::NoRoom => e.no_room,
        GuestFatal::WrongCode => e.wrong_code,
        GuestFatal::Outdated => e.outdated,
        GuestFatal::RelayBusy => e.relay_busy,
        GuestFatal::HostUnreachable => e.host_unreachable,
        GuestFatal::ConnectionNotAccepted => e.connection_not_accepted,
        GuestFatal::RoomClosedByHost => e.room_closed_by_host,
    }
    .into()
}

fn host_fatal_text(fatal: HostFatal) -> String {
    let e = &crate::i18n::text().errors;
    match fatal {
        HostFatal::Outdated => e.outdated,
        HostFatal::TooManyAttempts => e.too_many_attempts,
    }
    .into()
}

pub async fn host(relay: String, events: mpsc::Sender<Event>, origin: Instant) {
    host_with_tls(relay, ClientTls::webpki(), events, origin).await
}

pub async fn host_with_tls(
    relay: String,
    tls: ClientTls,
    events: mpsc::Sender<Event>,
    origin: Instant,
) {
    let endpoint = match Endpoint::parse(&relay) {
        Ok(endpoint) => endpoint,
        Err(error) => {
            let _ = events.send(Event::Rejected(error)).await;
            return;
        }
    };
    let mut link = HostLink::new(&crate::discovery::local_name());
    link.start(elapsed_ms(origin));
    let mut sockets = Sockets::default();
    let (sock_tx, mut sock_rx) = mpsc::unbounded_channel::<SockEvent>();
    let mut control_seq = 0u64;
    let mut control_key: Option<SockKey> = None;
    let mut control_connect_at: Option<f64> = None;
    let mut guest_rx: Option<mpsc::Receiver<Message>> = None;
    let mut ticker = interval(TICK);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);

    loop {
        for cmd in link.take_commands() {
            match cmd {
                SocketCommand::ConnectControl { at } => {
                    control_connect_at = Some(at);
                }
                SocketCommand::CloseControl => {
                    if let Some(key) = control_key.take() {
                        sockets.abort(key);
                    }
                }
                SocketCommand::OpenAccept { id } => {
                    sockets.spawn(
                        SockKey::Accept(id),
                        endpoint.clone(),
                        tls.clone(),
                        sock_tx.clone(),
                    );
                }
                SocketCommand::CloseAccept { id } => {
                    let key = SockKey::Accept(id);
                    sockets.send(key, link.take_accept_output(id));
                    let _ = sockets.close_graceful(key);
                }
            }
        }
        if let Some(key) = control_key {
            sockets.send(key, link.take_control_output());
        }
        if let Some(id) = link.active_id() {
            sockets.send(SockKey::Accept(id), link.take_accept_output(id));
        }

        let now = elapsed_ms(origin);
        if control_connect_at.is_some_and(|at| now >= at) {
            control_connect_at = None;
            control_seq += 1;
            let key = SockKey::Control(control_seq);
            control_key = Some(key);
            sockets.spawn(key, endpoint.clone(), tls.clone(), sock_tx.clone());
        }

        let link_events = tokio::select! {
            _ = ticker.tick() => link.tick(elapsed_ms(origin)),
            Some(mut msg) = async {
                match guest_rx.as_mut() {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                if let Message::Pong { sent_host_ms, .. } = &mut msg {
                    *sent_host_ms = elapsed_ms(origin);
                }
                let bye = matches!(msg, Message::Bye);
                if let Some(id) = link.active_id() {
                    if link.send(&msg).is_ok() {
                        sockets.send(SockKey::Accept(id), link.take_accept_output(id));
                    }
                    if bye {
                        let key = SockKey::Accept(id);
                        wait_farewell(key, &mut sock_rx).await;
                        link.drop_guest();
                        sockets.abort(key);
                        guest_rx = None;
                    }
                }
                Vec::new()
            }
            Some(sock_ev) = sock_rx.recv() => match sock_ev {
                SockEvent::Open(key, tx) => {
                    let now = elapsed_ms(origin);
                    match key {
                        SockKey::Control(_) if Some(key) == control_key => {
                            sockets.senders.insert(key, tx);
                            link.control_open(now);
                            sockets.send(key, link.take_control_output());
                        }
                        SockKey::Accept(id) => {
                            sockets.senders.insert(key, tx);
                            link.accept_open(id, now);
                            sockets.send(key, link.take_accept_output(id));
                        }
                        _ => {}
                    }
                    Vec::new()
                }
                SockEvent::Data(key, bytes) => {
                    let now = elapsed_ms(origin);
                    match key {
                        SockKey::Control(_) if Some(key) == control_key => {
                            link.control_data(&bytes, now)
                        }
                        SockKey::Accept(id) => {
                            let evs = link.accept_data(id, &bytes, now);
                            sockets.send(key, link.take_accept_output(id));
                            evs
                        }
                        _ => Vec::new(),
                    }
                }
                SockEvent::TlsError(key) => {
                    sockets.finish(key);
                    if Some(key) == control_key {
                        let _ = events
                            .send(Event::Rejected(crate::i18n::text().errors.tls_error.into()))
                            .await;
                        return;
                    }
                    Vec::new()
                }
                SockEvent::Failed(key) => {
                    sockets.finish(key);
                    let now = elapsed_ms(origin);
                    match key {
                        SockKey::Control(_) if Some(key) == control_key => {
                            control_key = None;
                            link.control_connect_failed(now).into_iter().collect()
                        }
                        SockKey::Accept(id) => link.accept_closed(id).into_iter().collect(),
                        _ => Vec::new(),
                    }
                }
                SockEvent::Closed(key) => {
                    sockets.finish(key);
                    let now = elapsed_ms(origin);
                    match key {
                        SockKey::Control(_) if Some(key) == control_key => {
                            control_key = None;
                            link.control_closed(now).into_iter().collect()
                        }
                        SockKey::Accept(id) => link.accept_closed(id).into_iter().collect(),
                        _ => Vec::new(),
                    }
                }
            }
        };

        for event in link_events {
            let stop = match event {
                HostEvent::RoomCode(code) => events.send(Event::RoomCode(code)).await.is_err(),
                HostEvent::RelayOffline => events.send(Event::RelayOffline).await.is_err(),
                HostEvent::WrongCode => events.send(Event::WrongCode).await.is_err(),
                HostEvent::Connected { peer } => {
                    let (tx, rx) = mpsc::channel(64);
                    guest_rx = Some(rx);
                    events.send(Event::PeerName(peer)).await.is_err()
                        || events.send(Event::Connected(tx)).await.is_err()
                }
                HostEvent::Message(msg, received_ms) => {
                    let at = origin + Duration::from_secs_f64((received_ms / 1000.0).max(0.0));
                    events.send(Event::Message(msg, at)).await.is_err()
                }
                HostEvent::Disconnected => {
                    guest_rx = None;
                    events.send(Event::Disconnected).await.is_err()
                }
                HostEvent::PeerLeft => {
                    guest_rx = None;
                    events.send(Event::PeerLeft).await.is_err()
                }
                HostEvent::Fatal(fatal) => {
                    for cmd in link.take_commands() {
                        if let SocketCommand::CloseAccept { id } = cmd {
                            let key = SockKey::Accept(id);
                            sockets.send(key, link.take_accept_output(id));
                            if let Some(handle) = sockets.close_graceful(key) {
                                let _ = timeout(FAREWELL_FLUSH, handle).await;
                            }
                        }
                    }
                    let _ = events.send(Event::Rejected(host_fatal_text(fatal))).await;
                    return;
                }
            };
            if stop {
                return;
            }
        }
    }
}

pub async fn guest(relay: String, code: Code, events: mpsc::Sender<Event>, origin: Instant) {
    guest_with_tls(relay, code, ClientTls::webpki(), events, origin).await
}

pub async fn guest_with_tls(
    relay: String,
    code: Code,
    tls: ClientTls,
    events: mpsc::Sender<Event>,
    origin: Instant,
) {
    let endpoint = match Endpoint::parse(&relay) {
        Ok(endpoint) => endpoint,
        Err(error) => {
            let _ = events.send(Event::Rejected(error)).await;
            return;
        }
    };
    let mut link = GuestLink::new(code, &crate::discovery::local_name());
    let mut sockets = Sockets::default();
    let (sock_tx, mut sock_rx) = mpsc::unbounded_channel::<SockEvent>();
    let mut seq = 0u64;
    let mut active_key: Option<SockKey> = None;
    let mut connect_at = Some(elapsed_ms(origin));
    let mut out_rx: Option<mpsc::Receiver<Message>> = None;
    let mut ticker = interval(TICK);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);

    loop {
        let now = elapsed_ms(origin);
        if connect_at.is_some_and(|at| now >= at) {
            connect_at = None;
            seq += 1;
            let key = SockKey::Guest(seq);
            active_key = Some(key);
            sockets.spawn(key, endpoint.clone(), tls.clone(), sock_tx.clone());
        }

        let link_events = tokio::select! {
            _ = ticker.tick() => link.tick(elapsed_ms(origin)).into_iter().collect(),
            Some(msg) = async {
                match out_rx.as_mut() {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                let bye = matches!(msg, Message::Bye);
                if let Some(key) = active_key {
                    if link.send(&msg).is_ok() {
                        sockets.send(key, link.take_output());
                    }
                    if bye {
                        wait_farewell(key, &mut sock_rx).await;
                        link.leave();
                        sockets.abort(key);
                        return;
                    }
                }
                Vec::new()
            }
            Some(sock_ev) = sock_rx.recv() => match sock_ev {
                SockEvent::Open(key, tx) if Some(key) == active_key => {
                    sockets.senders.insert(key, tx);
                    if link.open(elapsed_ms(origin)).is_ok() {
                        sockets.send(key, link.take_output());
                        Vec::new()
                    } else {
                        vec![link.connect_failed(elapsed_ms(origin))]
                    }
                }
                SockEvent::Data(key, bytes) if Some(key) == active_key => {
                    let evs = link.receive(&bytes, elapsed_ms(origin));
                    sockets.send(key, link.take_output());
                    evs
                }
                SockEvent::TlsError(key) if Some(key) == active_key => {
                    sockets.finish(key);
                    let _ = events
                        .send(Event::Rejected(crate::i18n::text().errors.tls_error.into()))
                        .await;
                    return;
                }
                SockEvent::Failed(key) if Some(key) == active_key => {
                    sockets.finish(key);
                    active_key = None;
                    vec![link.connect_failed(elapsed_ms(origin))]
                }
                SockEvent::Closed(key) if Some(key) == active_key => {
                    sockets.finish(key);
                    active_key = None;
                    link.closed(elapsed_ms(origin)).into_iter().collect()
                }
                _ => Vec::new(),
            }
        };

        for event in link_events {
            match event {
                GuestEvent::Connected { peer } => {
                    let (tx, rx) = mpsc::channel(64);
                    out_rx = Some(rx);
                    if events.send(Event::PeerName(peer)).await.is_err()
                        || events.send(Event::Connected(tx)).await.is_err()
                    {
                        return;
                    }
                }
                GuestEvent::Message(msg) => {
                    if events
                        .send(Event::Message(msg, Instant::now()))
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
                GuestEvent::Lost => {
                    if let Some(key) = active_key.take() {
                        sockets.abort(key);
                    }
                    out_rx = None;
                    if events.send(Event::Disconnected).await.is_err() {
                        return;
                    }
                    connect_at = Some(elapsed_ms(origin) + RETRY_MS);
                }
                GuestEvent::Retry { at } => {
                    if let Some(key) = active_key.take() {
                        sockets.abort(key);
                    }
                    let was_connected = out_rx.take().is_some();
                    if (was_connected || link.key().is_some())
                        && events.send(Event::Disconnected).await.is_err()
                    {
                        return;
                    }
                    connect_at = Some(at);
                }
                GuestEvent::PeerLeft => {
                    let _ = events.send(Event::PeerLeft).await;
                    return;
                }
                GuestEvent::Fatal(fatal) => {
                    let _ = events.send(Event::Rejected(guest_fatal_text(fatal))).await;
                    return;
                }
                GuestEvent::Closed => return,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_addresses_default_the_port_and_reject_garbage() {
        assert_eq!(
            relay_address("relay.pedrosales.dev").unwrap(),
            "relay.pedrosales.dev:7843"
        );
        assert_eq!(
            relay_address(" relay.example.com:9000 ").unwrap(),
            "relay.example.com:9000"
        );
        assert_eq!(relay_address("10.0.0.2").unwrap(), "10.0.0.2:7843");
        assert_eq!(relay_address("[::1]:7843").unwrap(), "[::1]:7843");
        assert_eq!(relay_address("[::1]").unwrap(), "[::1]:7843");
        assert_eq!(relay_address("::1").unwrap(), "[::1]:7843");
        assert_eq!(relay_address("localhost").unwrap(), "localhost:7843");
        assert_eq!(relay_address(DEFAULT_RELAY).unwrap(), DEFAULT_RELAY);
        assert_eq!(
            relay_address("tls://relay.example.com").unwrap(),
            "tls://relay.example.com:7843"
        );
        assert_eq!(
            relay_address("TLS://relay.example.com:9443").unwrap(),
            "tls://relay.example.com:9443"
        );
        assert_eq!(
            relay_address("tls://127.0.0.1:7843").unwrap(),
            "tls://127.0.0.1:7843"
        );
        assert_eq!(relay_address("tls://[::1]").unwrap(), "tls://[::1]:7843");
        assert_eq!(
            relay_address("tcp://relay.example.com").unwrap(),
            "tcp://relay.example.com:7843"
        );
        assert_eq!(
            relay_address("TCP://relay.example.com:9000").unwrap(),
            "tcp://relay.example.com:9000"
        );
        assert_eq!(
            relay_address("tcp://127.0.0.1:7843").unwrap(),
            "tcp://127.0.0.1:7843"
        );
        for invalid in [
            "",
            "relay:0",
            "relay:abc",
            "re lay",
            "-relay",
            "relay/x:7843",
            "127.0.0.1:0",
            "[::1]:0",
            "http://relay.example.com:7843",
            "https://relay.example.com:7843",
            "://relay.example.com:7843",
            "tls://",
            "tcp://",
            "tls://relay:0",
            "tcp://127.0.0.1:0",
            "tls://relay.example.com/path",
            "relay..example.com:7843",
        ] {
            let error = relay_address(invalid).expect_err(invalid);
            assert!(
                error == crate::i18n::text().errors.relay_format,
                "{invalid}: {error}"
            );
        }
    }

    #[test]
    fn bare_hostnames_default_to_tls_while_ips_and_localhost_default_to_tcp() {
        for tls_input in [
            DEFAULT_RELAY,
            "relay.pedrosales.dev",
            "relay.example.com:9443",
            "tls://relay.example.com",
            "tls://localhost:7843",
            "tls://127.0.0.1:7843",
            "tls://[::1]:7843",
        ] {
            assert!(Endpoint::parse(tls_input).unwrap().tls, "{tls_input}");
        }
        for tcp_input in [
            "127.0.0.1:7843",
            "127.0.0.1",
            "10.0.0.2",
            "[::1]:7843",
            "[::1]",
            "::1",
            "localhost",
            "LOCALHOST:7843",
            "localhost.:7843",
            "tcp://relay.pedrosales.dev:7843",
            "tcp://relay.example.com",
            "tcp://127.0.0.1:7843",
        ] {
            assert!(!Endpoint::parse(tcp_input).unwrap().tls, "{tcp_input}");
        }
    }

    #[test]
    fn client_tls_rejects_empty_or_invalid_pem() {
        assert!(ClientTls::from_pem(b"").is_err());
        assert!(ClientTls::from_pem(b"not a cert").is_err());
        let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        assert!(ClientTls::from_pem(cert.cert.pem().as_bytes()).is_ok());
    }
}
