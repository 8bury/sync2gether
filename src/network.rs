use crate::protocol::{MAX_MESSAGE, Message, VERSION};
use std::{
    io,
    net::SocketAddr,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    time::{sleep, timeout},
};

pub mod relay;
pub mod rooms;
pub mod secure;

pub const SILENCE_TIMEOUT: Duration = Duration::from_secs(5);
pub const FAREWELL: Duration = Duration::from_secs(1);
const MAX_REFUSALS: u32 = 3;
const OUTGOING: usize = 64;

pub enum Event {
    ApprovalRequested {
        id: u64,
        name: String,
        address: SocketAddr,
        reply: tokio::sync::oneshot::Sender<bool>,
    },
    ApprovalFinished {
        id: u64,
    },
    WaitingApproval,
    Rejected(String),

    RoomCode(String),
    RelayOffline,
    WrongCode,
    PeerName(String),

    Connected(mpsc::Sender<Message>),
    Message(Box<Message>, Instant),
    Disconnected,
    PeerLeft,
    Error(String),
    DiscoveryUnavailable,
}

pub fn allowed_address(addr: SocketAddr) -> bool {
    addr.port() != 0
        && !addr.ip().is_unspecified()
        && !addr.ip().is_multicast()
        && match addr.ip() {
            std::net::IpAddr::V4(ip) => !ip.is_broadcast() && ip.octets()[0] != 0,
            std::net::IpAddr::V6(_) => true,
        }
}

pub async fn write_message<W: AsyncWrite + Unpin>(
    writer: &mut W,
    message: &Message,
) -> io::Result<()> {
    let bytes = serde_json::to_vec(message).map_err(io::Error::other)?;
    if bytes.len() > MAX_MESSAGE {
        return Err(io::Error::other(
            crate::i18n::text().errors.message_too_large,
        ));
    }
    writer.write_u32(bytes.len() as u32).await?;
    writer.write_all(&bytes).await
}
pub async fn read_message<R: AsyncRead + Unpin>(reader: &mut R) -> io::Result<Message> {
    let size = reader.read_u32().await? as usize;
    if size == 0 || size > MAX_MESSAGE {
        return Err(io::Error::other(
            crate::i18n::text().errors.invalid_message_size,
        ));
    }
    let mut bytes = vec![0; size];
    reader.read_exact(&mut bytes).await?;
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}
pub(crate) trait Inbound: Send {
    fn recv(&mut self) -> impl Future<Output = io::Result<Message>> + Send;
}
pub(crate) trait Outbound: Send {
    fn send(&mut self, message: &Message) -> impl Future<Output = io::Result<()>> + Send;
}
struct Plain<T>(T);
impl<R: AsyncRead + Unpin + Send> Inbound for Plain<R> {
    async fn recv(&mut self) -> io::Result<Message> {
        read_message(&mut self.0).await
    }
}
impl<W: AsyncWrite + Unpin + Send> Outbound for Plain<W> {
    async fn send(&mut self, message: &Message) -> io::Result<()> {
        write_message(&mut self.0, message).await
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ended {
    Lost,
    PeerLeft,
    Left,
}

async fn connection(stream: TcpStream, events: &mpsc::Sender<Event>, origin: Instant) -> Ended {
    let _ = stream.set_nodelay(true);
    let (reader, writer) = stream.into_split();
    exchange(Plain(reader), Plain(writer), events, origin).await
}
async fn exchange(
    mut reader: impl Inbound,
    mut writer: impl Outbound,
    events: &mpsc::Sender<Event>,
    origin: Instant,
) -> Ended {
    let (tx, mut rx) = mpsc::channel(OUTGOING);
    if events.send(Event::Connected(tx)).await.is_err() {
        return Ended::Left;
    }
    let draining = AtomicBool::new(false);
    let incoming = async {
        loop {
            match timeout(SILENCE_TIMEOUT, reader.recv()).await {
                Ok(Ok(Message::Bye)) => return Ended::PeerLeft,
                Ok(Ok(_)) if draining.load(Ordering::Relaxed) => {}
                Ok(Ok(message)) => {
                    if events
                        .send(Event::Message(Box::new(message), Instant::now()))
                        .await
                        .is_err()
                    {
                        draining.store(true, Ordering::Relaxed);
                    }
                }
                _ => return Ended::Lost,
            }
        }
    };
    let outgoing = async {
        while let Some(mut message) = rx.recv().await {
            if let Message::Pong { sent_host_ms, .. } = &mut message {
                *sent_host_ms = origin.elapsed().as_secs_f64() * 1000.0;
            }
            let farewell = matches!(message, Message::Bye);
            if !matches!(
                timeout(SILENCE_TIMEOUT, writer.send(&message)).await,
                Ok(Ok(()))
            ) {
                return Ended::Lost;
            }
            if farewell {
                return Ended::Left;
            }
        }
        Ended::Lost
    };
    tokio::pin!(incoming, outgoing);
    let ended = tokio::select! {
        ended = &mut incoming => ended,
        ended = &mut outgoing => {
            if ended == Ended::Left {
                draining.store(true, Ordering::Relaxed);
                let _ = timeout(FAREWELL, &mut incoming).await;
            }
            ended
        }
    };
    let _ = events
        .send(match ended {
            Ended::PeerLeft => Event::PeerLeft,
            Ended::Lost | Ended::Left => Event::Disconnected,
        })
        .await;
    ended
}

pub async fn host(
    listener: TcpListener,
    key: String,
    events: mpsc::Sender<Event>,
    origin: Instant,
) {
    loop {
        let Ok((mut stream, addr)) = listener.accept().await else {
            break;
        };
        if !allowed_address(addr) {
            continue;
        }
        let hello = timeout(Duration::from_secs(3), read_message(&mut stream)).await;
        if !matches!(hello, Ok(Ok(Message::Hello { version: VERSION, key: ref supplied })) if supplied == &key)
        {
            continue;
        }
        if !matches!(
            timeout(
                Duration::from_secs(2),
                write_message(&mut stream, &Message::Welcome { version: VERSION })
            )
            .await,
            Ok(Ok(()))
        ) {
            continue;
        }
        connection(stream, &events, origin).await;
    }
}
pub async fn guest(addr: SocketAddr, key: String, events: mpsc::Sender<Event>, origin: Instant) {
    let mut refusals = 0;
    loop {
        if let Ok(Ok(mut stream)) = timeout(Duration::from_secs(3), TcpStream::connect(addr)).await
        {
            let hello = Message::Hello {
                version: VERSION,
                key: key.clone(),
            };
            let welcome = async {
                write_message(&mut stream, &hello).await?;
                read_message(&mut stream).await
            };
            match timeout(Duration::from_secs(3), welcome).await {
                Ok(Ok(Message::Welcome { version: VERSION })) => {
                    refusals = 0;
                    if connection(stream, &events, origin).await != Ended::Lost {
                        return;
                    }
                }
                Ok(_) => {
                    refusals += 1;
                    if refusals >= MAX_REFUSALS {
                        let _ = events
                            .send(Event::Rejected(
                                crate::i18n::text().errors.room_refused.into(),
                            ))
                            .await;
                        return;
                    }
                    let _ = events
                        .send(Event::Error(crate::i18n::text().errors.room_refused.into()))
                        .await;
                }
                Err(_) => {
                    let _ = events
                        .send(Event::Error(crate::i18n::text().errors.room_refused.into()))
                        .await;
                }
            }
        } else {
            let _ = events.send(Event::Disconnected).await;
        }
        sleep(Duration::from_secs(1)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn frames_roundtrip_and_reject_oversized_input() {
        let (mut a, mut b) = tokio::io::duplex(MAX_MESSAGE * 2);
        write_message(
            &mut a,
            &Message::Request(crate::protocol::Control::Seek(12.5)),
        )
        .await
        .unwrap();
        assert!(matches!(
            read_message(&mut b).await.unwrap(),
            Message::Request(crate::protocol::Control::Seek(12.5))
        ));
        a.write_u32(MAX_MESSAGE as u32 + 1).await.unwrap();
        assert!(read_message(&mut b).await.is_err());
    }
    #[test]
    fn unicast_addresses_work_without_a_specific_vpn() {
        for address in [
            "127.0.0.1:7842",
            "100.64.1.2:7842",
            "100.127.255.254:7842",
            "[fd7a:115c:a1e0::1]:7842",
            "[::1]:7842",
            "192.168.1.1:7842",
            "26.1.2.3:9000",
            "8.8.8.8:7842",
        ] {
            assert!(allowed_address(address.parse().unwrap()));
        }
        for address in [
            "0.0.0.0:7842",
            "255.255.255.255:7842",
            "239.255.78.42:7842",
            "127.0.0.1:0",
            "[::]:7842",
        ] {
            assert!(!allowed_address(address.parse().unwrap()));
        }
    }
}
