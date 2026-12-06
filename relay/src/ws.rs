use super::{RelayStream, Server};
use futures_util::{Sink, Stream};
use std::{
    io,
    net::{IpAddr, SocketAddr},
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    task::{Context, Poll, ready},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
    sync::Semaphore,
    time::{Interval, MissedTickBehavior, interval, sleep, timeout},
};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{
        Bytes, Message,
        handshake::server::{Callback, ErrorResponse, Request, Response},
        http::StatusCode,
        protocol::WebSocketConfig,
    },
};

pub const PATH: &str = "/relay";
const UPGRADE: Duration = Duration::from_secs(5);
const MAX_WS_MESSAGE: usize = 64 * 1024;
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(15);
const KEEPALIVE_TIMEOUT: Duration = Duration::from_secs(45);
const PENDING_UPGRADES: usize = 256;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Config {
    pub origins: Vec<String>,
    pub client_ip_header: Option<String>,
}

pub(crate) async fn serve(server: Arc<Server>, listener: TcpListener, config: Config) {
    let config = Arc::new(config);
    let upgrades = Arc::new(Semaphore::new(PENDING_UPGRADES));
    loop {
        let (tcp, peer) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(_) => {
                sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let Ok(permit) = upgrades.clone().try_acquire_owned() else {
            continue;
        };
        let server = server.clone();
        let config = config.clone();
        tokio::spawn(async move {
            let upgraded = timeout(UPGRADE, upgrade(tcp, peer, &config)).await;
            drop(permit);
            let Ok(Some((socket, address))) = upgraded else {
                return;
            };
            let Some(admission) = server.admit(address) else {
                return;
            };
            let stream = RelayStream::Ws(Box::new(WsStream::new(socket)));
            let _ = server.handle_web(stream, admission).await;
        });
    }
}

async fn upgrade(
    tcp: TcpStream,
    peer: SocketAddr,
    config: &Config,
) -> Option<(WebSocketStream<TcpStream>, IpAddr)> {
    let _ = tcp.set_nodelay(true);
    let mut address = peer.ip().to_canonical();
    let gate = Gate {
        config,
        peer,
        address: &mut address,
    };
    let socket = tokio_tungstenite::accept_hdr_async_with_config(tcp, gate, Some(ws_config()))
        .await
        .ok()?;
    Some((socket, address))
}

fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(MAX_WS_MESSAGE))
        .max_frame_size(Some(MAX_WS_MESSAGE))
}

struct Gate<'a> {
    config: &'a Config,
    peer: SocketAddr,
    address: &'a mut IpAddr,
}

impl Callback for Gate<'_> {
    fn on_request(self, request: &Request, response: Response) -> Result<Response, ErrorResponse> {
        match client_address(request, self.config, self.peer) {
            Ok(address) => {
                *self.address = address;
                Ok(response)
            }
            Err(status) => Err(refuse(status)),
        }
    }
}

fn client_address(
    request: &Request,
    config: &Config,
    peer: SocketAddr,
) -> Result<IpAddr, StatusCode> {
    if request.uri().path() != PATH {
        return Err(StatusCode::NOT_FOUND);
    }
    let origin = request
        .headers()
        .get("origin")
        .and_then(|value| value.to_str().ok());
    if !allowed_origin(&config.origins, origin) {
        return Err(StatusCode::FORBIDDEN);
    }
    let peer = peer.ip().to_canonical();
    match &config.client_ip_header {
        Some(header) if trusted_proxy(peer) => request
            .headers()
            .get(header.as_str())
            .and_then(|value| value.to_str().ok())
            .and_then(forwarded_client)
            .ok_or(StatusCode::BAD_REQUEST),
        _ => Ok(peer),
    }
}

fn refuse(status: StatusCode) -> ErrorResponse {
    let mut response = ErrorResponse::new(None);
    *response.status_mut() = status;
    response
}

pub fn allowed_origin(origins: &[String], origin: Option<&str>) -> bool {
    origins.is_empty()
        || origin.is_some_and(|origin| {
            origins
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(origin))
        })
}

pub fn trusted_proxy(peer: IpAddr) -> bool {
    match peer {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local(),
    }
}

pub fn forwarded_client(value: &str) -> Option<IpAddr> {
    value
        .rsplit(',')
        .next()
        .map(str::trim)
        .and_then(|last| last.parse::<IpAddr>().ok())
        .map(|ip| ip.to_canonical())
}

pub(crate) struct Liveness {
    base: Instant,
    last: AtomicU64,
}

impl Liveness {
    fn new() -> Self {
        Self {
            base: Instant::now(),
            last: AtomicU64::new(0),
        }
    }

    fn touch(&self) {
        self.last
            .store(self.base.elapsed().as_millis() as u64, Ordering::Relaxed);
    }

    pub(crate) fn quiet_for(&self, limit: Duration) -> bool {
        let now = self.base.elapsed().as_millis() as u64;
        now.saturating_sub(self.last.load(Ordering::Relaxed)) >= limit.as_millis() as u64
    }
}

pub(crate) struct WsStream {
    socket: WebSocketStream<TcpStream>,
    pending: Bytes,
    keepalive: Interval,
    liveness: Arc<Liveness>,
    flushing: bool,
}

impl WsStream {
    fn new(socket: WebSocketStream<TcpStream>) -> Self {
        Self::with_interval(socket, KEEPALIVE_INTERVAL)
    }

    fn with_interval(socket: WebSocketStream<TcpStream>, every: Duration) -> Self {
        let mut keepalive = interval(every);
        keepalive.set_missed_tick_behavior(MissedTickBehavior::Delay);
        keepalive.reset();
        Self {
            socket,
            pending: Bytes::new(),
            keepalive,
            liveness: Arc::new(Liveness::new()),
            flushing: false,
        }
    }

    pub(crate) fn liveness(&self) -> Arc<Liveness> {
        self.liveness.clone()
    }

    fn flush_pending(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match ready!(Pin::new(&mut self.socket).poll_flush(cx)) {
            Ok(()) => {
                self.flushing = false;
                Poll::Ready(Ok(()))
            }
            Err(error) => Poll::Ready(Err(io::Error::other(error))),
        }
    }

    fn send_keepalive(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match ready!(Pin::new(&mut self.socket).poll_ready(cx)) {
            Ok(()) => {}
            Err(error) => return Poll::Ready(Err(io::Error::other(error))),
        }
        if let Err(error) = Pin::new(&mut self.socket).start_send(Message::Ping(Bytes::new())) {
            return Poll::Ready(Err(io::Error::other(error)));
        }
        self.flushing = true;
        self.flush_pending(cx)
    }
}

impl AsyncRead for WsStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        loop {
            if !self.pending.is_empty() {
                let take = self.pending.len().min(buf.remaining());
                let chunk = self.pending.split_to(take);
                buf.put_slice(&chunk);
                return Poll::Ready(Ok(()));
            }
            if self.flushing {
                ready!(self.flush_pending(cx))?;
            }
            match Pin::new(&mut self.socket).poll_next(cx) {
                Poll::Pending => match self.keepalive.poll_tick(cx) {
                    Poll::Ready(_) if self.liveness.quiet_for(KEEPALIVE_TIMEOUT) => {
                        return Poll::Ready(Ok(()));
                    }
                    Poll::Ready(_) => ready!(self.send_keepalive(cx))?,
                    Poll::Pending => return Poll::Pending,
                },
                Poll::Ready(Some(Ok(Message::Binary(bytes)))) => {
                    self.liveness.touch();
                    self.pending = bytes;
                }
                Poll::Ready(Some(Ok(Message::Ping(_)))) => {
                    self.liveness.touch();
                    self.flushing = true;
                }
                Poll::Ready(Some(Ok(Message::Pong(_) | Message::Frame(_)))) => {
                    self.liveness.touch();
                }
                Poll::Ready(Some(Ok(Message::Close(_))) | None) => return Poll::Ready(Ok(())),
                Poll::Ready(Some(Ok(Message::Text(_)))) => {
                    return Poll::Ready(Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Mensagem de texto no relay",
                    )));
                }
                Poll::Ready(Some(Err(error))) => {
                    return Poll::Ready(Err(io::Error::other(error)));
                }
            }
        }
    }
}

impl AsyncWrite for WsStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let socket = Pin::new(&mut self.socket);
        ready!(socket.poll_ready(cx)).map_err(io::Error::other)?;
        Pin::new(&mut self.socket)
            .start_send(Message::Binary(Bytes::copy_from_slice(buf)))
            .map_err(io::Error::other)?;
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.socket)
            .poll_flush(cx)
            .map_err(io::Error::other)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.socket)
            .poll_close(cx)
            .map_err(io::Error::other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::{SinkExt, StreamExt};
    use tokio::io::AsyncReadExt;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    async fn websocket_pair(every: Duration) -> (WsStream, WebSocketStream<TcpStream>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let service = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let socket = tokio_tungstenite::accept_async_with_config(tcp, Some(ws_config()))
                .await
                .unwrap();
            WsStream::with_interval(socket, every)
        });
        let request = format!("ws://{addr}{PATH}").into_client_request().unwrap();
        let tcp = TcpStream::connect(addr).await.unwrap();
        let (client, _) =
            tokio_tungstenite::client_async_with_config(request, tcp, Some(ws_config()))
                .await
                .unwrap();
        (service.await.unwrap(), client)
    }

    #[test]
    fn batched_frames_fit_in_a_single_websocket_message() {
        let limit = MAX_WS_MESSAGE;
        assert_eq!(limit, 64 * 1024);
        assert!(limit > 24 * 1024, "{limit}");
        assert!(KEEPALIVE_INTERVAL < KEEPALIVE_TIMEOUT);
    }

    #[tokio::test]
    async fn quiet_websockets_get_server_pings_and_survive_pongs() {
        let (mut stream, mut client) = websocket_pair(Duration::from_millis(20)).await;
        let mut buf = [0u8; 16];
        let mut pings = 0;
        let _ = timeout(Duration::from_secs(5), async {
            loop {
                tokio::select! {
                    read = stream.read(&mut buf) => {
                        assert!(read.is_ok(), "o fluxo silencioso devolveu erro");
                    }
                    frame = client.next() => match frame {
                        Some(Ok(Message::Ping(payload))) => {
                            pings += 1;
                            client.send(Message::Pong(payload)).await.unwrap();
                        }
                        Some(Ok(Message::Pong(_))) => {}
                        other => panic!("quadro inesperado: {other:?}"),
                    },
                }
            }
        })
        .await;
        assert!(pings >= 2, "pings recebidos: {pings}");
    }

    #[tokio::test]
    async fn large_batches_are_read_whole_and_text_is_refused() {
        let (mut stream, mut client) = websocket_pair(KEEPALIVE_INTERVAL).await;
        let payload = vec![9u8; 40 * 1024];
        client
            .send(Message::Binary(payload.clone().into()))
            .await
            .unwrap();
        let mut buf = vec![0u8; 16 * 1024];
        let mut got = Vec::new();
        while got.len() < payload.len() {
            let read = timeout(Duration::from_secs(5), stream.read(&mut buf))
                .await
                .unwrap()
                .unwrap();
            assert!(read > 0, "o fluxo terminou antes do lote inteiro");
            got.extend_from_slice(&buf[..read]);
        }
        assert_eq!(got, payload);
        client.send(Message::Text("olá".into())).await.unwrap();
        let error = timeout(Duration::from_secs(5), stream.read(&mut buf))
            .await
            .unwrap()
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn origins_and_forwarded_addresses_are_checked() {
        assert!(allowed_origin(&[], None));
        let origins = vec!["https://assistir.example".to_owned()];
        assert!(allowed_origin(&origins, Some("https://assistir.example")));
        assert!(!allowed_origin(&origins, Some("https://evil.example")));
        assert!(!allowed_origin(&origins, None));
        assert!(trusted_proxy("127.0.0.1".parse().unwrap()));
        assert!(trusted_proxy("10.0.1.2".parse().unwrap()));
        assert!(trusted_proxy("fd00::1".parse().unwrap()));
        assert!(!trusted_proxy("203.0.113.9".parse().unwrap()));
        assert_eq!(
            forwarded_client("198.51.100.1, 203.0.113.9"),
            Some("203.0.113.9".parse().unwrap())
        );
        assert_eq!(
            forwarded_client("::ffff:198.51.100.7"),
            Some("198.51.100.7".parse().unwrap())
        );
        assert_eq!(forwarded_client("unknown"), None);
    }

    #[test]
    fn upgrades_check_path_origin_and_trusted_forwarded_addresses() {
        let config = Config {
            origins: vec!["https://assistir.example".into()],
            client_ip_header: Some("x-real-ip".into()),
        };
        let request = |path: &str, origin: &str, forwarded: Option<&str>| {
            let mut builder = Request::builder().uri(path).header("origin", origin);
            if let Some(forwarded) = forwarded {
                builder = builder.header("x-real-ip", forwarded);
            }
            builder.body(()).unwrap()
        };
        let proxy: SocketAddr = "172.18.0.5:41000".parse().unwrap();
        let public: SocketAddr = "203.0.113.9:41000".parse().unwrap();
        let good = "https://assistir.example";
        assert_eq!(
            client_address(&request(PATH, good, Some("198.51.100.4")), &config, proxy),
            Ok("198.51.100.4".parse().unwrap())
        );
        assert_eq!(
            client_address(&request(PATH, good, Some("198.51.100.4")), &config, public),
            Ok(public.ip())
        );
        assert_eq!(
            client_address(&request(PATH, good, None), &config, proxy),
            Err(StatusCode::BAD_REQUEST)
        );
        assert_eq!(
            client_address(&request("/outro", good, None), &config, public),
            Err(StatusCode::NOT_FOUND)
        );
        assert_eq!(
            client_address(
                &request(PATH, "https://evil.example", None),
                &config,
                public
            ),
            Err(StatusCode::FORBIDDEN)
        );
    }
}
