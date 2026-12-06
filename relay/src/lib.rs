use serde::{Serialize, de::DeserializeOwned};
use std::{
    collections::HashMap,
    io,
    net::IpAddr,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf, ReadHalf, WriteHalf},
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot},
    time::{sleep, timeout},
};
use tokio_rustls::TlsAcceptor;

pub mod tls;
pub mod ws;

pub use sync2gether_core::relay_wire::{
    MAX_CONTROL, PORT, Reply, Request, VERSION, valid_room, valid_secret,
};
pub const KEEPALIVE: Duration = Duration::from_secs(15);
pub const CONTROL_SILENCE: Duration = Duration::from_secs(45);
const FIRST_REQUEST: Duration = Duration::from_secs(5);
const WRITE: Duration = Duration::from_secs(5);

fn same_secret(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0, |acc, (x, y)| acc | (x ^ y))
            == 0
}

pub async fn write_frame<W: AsyncWrite + Unpin, T: Serialize>(
    writer: &mut W,
    message: &T,
) -> io::Result<()> {
    let bytes = serde_json::to_vec(message).map_err(io::Error::other)?;
    if bytes.len() > MAX_CONTROL {
        return Err(io::Error::other("Mensagem de controle excede o limite"));
    }
    writer.write_u32(bytes.len() as u32).await?;
    writer.write_all(&bytes).await?;
    writer.flush().await
}
pub async fn read_frame<R: AsyncRead + Unpin, T: DeserializeOwned>(
    reader: &mut R,
) -> io::Result<T> {
    let size = reader.read_u32().await? as usize;
    if size == 0 || size > MAX_CONTROL {
        return Err(io::Error::other("Tamanho de mensagem de controle inválido"));
    }
    let mut bytes = vec![0; size];
    reader.read_exact(&mut bytes).await?;
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}

#[derive(Clone, Debug)]
pub struct Limits {
    pub connections: usize,
    pub per_address: usize,
    pub rooms: usize,
    pub rooms_per_address: usize,
    pub grace: Duration,
    pub accept: Duration,
    pub idle: Duration,
    pub bytes_per_second: usize,
    pub pending_per_room: usize,
    pub pipes_per_room: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            connections: 4096,
            per_address: 32,
            rooms: 10_000,
            rooms_per_address: 8,
            grace: Duration::from_secs(120),
            accept: Duration::from_secs(10),
            idle: Duration::from_secs(30),
            bytes_per_second: 256 * 1024,
            pending_per_room: 4,
            pipes_per_room: 2,
        }
    }
}

pub(crate) enum RelayStream {
    Plain(TcpStream),
    Tls(Box<tokio_rustls::server::TlsStream<TcpStream>>),
    Ws(Box<ws::WsStream>),
    #[cfg(test)]
    Duplex(tokio::io::DuplexStream),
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
            Self::Ws(stream) => Pin::new(stream).poll_read(cx, buf),
            #[cfg(test)]
            Self::Duplex(stream) => Pin::new(stream).poll_read(cx, buf),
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
            Self::Ws(stream) => Pin::new(stream).poll_write(cx, buf),
            #[cfg(test)]
            Self::Duplex(stream) => Pin::new(stream).poll_write(cx, buf),
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut *self {
            Self::Plain(stream) => Pin::new(stream).poll_flush(cx),
            Self::Tls(stream) => Pin::new(stream).poll_flush(cx),
            Self::Ws(stream) => Pin::new(stream).poll_flush(cx),
            #[cfg(test)]
            Self::Duplex(stream) => Pin::new(stream).poll_flush(cx),
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut *self {
            Self::Plain(stream) => Pin::new(stream).poll_shutdown(cx),
            Self::Tls(stream) => Pin::new(stream).poll_shutdown(cx),
            Self::Ws(stream) => Pin::new(stream).poll_shutdown(cx),
            #[cfg(test)]
            Self::Duplex(stream) => Pin::new(stream).poll_shutdown(cx),
        }
    }
}

impl RelayStream {
    fn liveness(&self) -> Option<Arc<ws::Liveness>> {
        match self {
            Self::Ws(stream) => Some(stream.liveness()),
            _ => None,
        }
    }
}

struct Room {
    secret: String,
    owner: IpAddr,
    control: Option<(u64, mpsc::Sender<Reply>)>,
    pending: usize,
    pipes: usize,
    generation: u64,
}
struct Ticket {
    room: String,
    deliver: oneshot::Sender<(RelayStream, Admission)>,
}
#[derive(Default)]
struct State {
    rooms: HashMap<String, Room>,
    tickets: HashMap<u64, Ticket>,
    addresses: HashMap<IpAddr, usize>,
    connections: usize,
    pipes: usize,
    next: u64,
    generations: u64,
}

#[derive(Debug, PartialEq, Eq)]
enum Pipe {
    Taken,
    Full,
    Gone,
}

impl State {
    fn new_generation(&mut self) -> u64 {
        self.generations += 1;
        self.generations
    }

    fn leave_pending(&mut self, room: &str, generation: u64) {
        if let Some(existing) = self.rooms.get_mut(room)
            && existing.generation == generation
        {
            existing.pending = existing.pending.saturating_sub(1);
        }
    }

    fn take_pipe(&mut self, room: &str, generation: u64, limit: usize) -> Pipe {
        let Some(existing) = self
            .rooms
            .get_mut(room)
            .filter(|existing| existing.generation == generation)
        else {
            return Pipe::Gone;
        };
        if existing.pipes >= limit {
            return Pipe::Full;
        }
        existing.pipes += 1;
        self.pipes += 1;
        Pipe::Taken
    }

    fn release_pipe(&mut self, room: &str, generation: u64) {
        self.pipes = self.pipes.saturating_sub(1);
        if let Some(existing) = self.rooms.get_mut(room)
            && existing.generation == generation
        {
            existing.pipes = existing.pipes.saturating_sub(1);
        }
    }
}
pub(crate) struct Server {
    limits: Limits,
    tls: Option<TlsAcceptor>,
    state: Mutex<State>,
}

pub(crate) struct Admission {
    server: Arc<Server>,
    address: IpAddr,
}
impl Drop for Admission {
    fn drop(&mut self) {
        let mut state = self.server.state.lock().unwrap_or_else(|e| e.into_inner());
        state.connections -= 1;
        if let Some(count) = state.addresses.get_mut(&self.address) {
            *count -= 1;
            if *count == 0 {
                state.addresses.remove(&self.address);
            }
        }
    }
}

enum End {
    Closed,
    Lost,
    Replaced,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stats {
    pub connections: usize,
    pub rooms: usize,
    pub pipes: usize,
}

#[derive(Clone)]
pub struct Relay(Arc<Server>);

impl Relay {
    pub fn new(limits: Limits, tls: Option<TlsAcceptor>) -> Self {
        Self(Arc::new(Server {
            limits,
            tls,
            state: Mutex::new(State::default()),
        }))
    }
    pub fn stats(&self) -> Stats {
        self.0.stats()
    }
    pub async fn report(&self, report: impl Fn(Stats)) {
        let mut interval = tokio::time::interval(Duration::from_secs(3600));
        interval.tick().await;
        loop {
            interval.tick().await;
            report(self.stats());
        }
    }
    pub async fn serve(&self, listener: TcpListener) {
        loop {
            let (stream, address) = match listener.accept().await {
                Ok(accepted) => accepted,
                Err(_) => {
                    sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            let Some(admission) = self.0.admit(address.ip().to_canonical()) else {
                continue;
            };
            let server = self.0.clone();
            tokio::spawn(async move {
                let _ = server.handle(stream, admission).await;
            });
        }
    }
    pub async fn serve_ws(&self, listener: TcpListener, config: ws::Config) {
        ws::serve(self.0.clone(), listener, config).await
    }
}

pub async fn serve(listener: TcpListener, limits: Limits) {
    serve_with_stats(listener, limits, |_| {}).await
}

pub async fn serve_with_stats(
    listener: TcpListener,
    limits: Limits,
    report: impl Fn(Stats) + Send + 'static,
) {
    serve_inner(listener, Relay::new(limits, None), report).await
}

pub async fn serve_tls(listener: TcpListener, limits: Limits, tls: TlsAcceptor) {
    serve_tls_with_stats(listener, limits, tls, |_| {}).await
}

pub async fn serve_tls_with_stats(
    listener: TcpListener,
    limits: Limits,
    tls: TlsAcceptor,
    report: impl Fn(Stats) + Send + 'static,
) {
    serve_inner(listener, Relay::new(limits, Some(tls)), report).await
}

async fn serve_inner(listener: TcpListener, relay: Relay, report: impl Fn(Stats) + Send + 'static) {
    let reporting = relay.clone();
    tokio::spawn(async move { reporting.report(report).await });
    relay.serve(listener).await
}

impl Server {
    fn stats(&self) -> Stats {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        Stats {
            connections: state.connections,
            rooms: state.rooms.len(),
            pipes: state.pipes,
        }
    }
    pub(crate) fn admit(self: &Arc<Self>, address: IpAddr) -> Option<Admission> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let from_address = state.addresses.get(&address).copied().unwrap_or(0);
        if state.connections >= self.limits.connections || from_address >= self.limits.per_address {
            return None;
        }
        state.connections += 1;
        *state.addresses.entry(address).or_default() += 1;
        Some(Admission {
            server: self.clone(),
            address,
        })
    }

    async fn handle(self: Arc<Self>, tcp: TcpStream, admission: Admission) -> io::Result<()> {
        self.handle_with_timeout(tcp, admission, FIRST_REQUEST)
            .await
    }

    async fn handle_with_timeout(
        self: Arc<Self>,
        tcp: TcpStream,
        admission: Admission,
        first_request: Duration,
    ) -> io::Result<()> {
        let _ = tcp.set_nodelay(true);
        let mut stream = match &self.tls {
            Some(acceptor) => {
                let tls = timeout(first_request, acceptor.accept(tcp)).await??;
                RelayStream::Tls(Box::new(tls))
            }
            None => RelayStream::Plain(tcp),
        };
        let request: Request = timeout(first_request, read_frame(&mut stream)).await??;
        self.dispatch(stream, admission, request).await
    }

    pub(crate) async fn handle_web(
        self: Arc<Self>,
        mut stream: RelayStream,
        admission: Admission,
    ) -> io::Result<()> {
        let request: Request = timeout(FIRST_REQUEST, read_frame(&mut stream)).await??;
        self.dispatch(stream, admission, request).await
    }

    async fn dispatch(
        self: Arc<Self>,
        mut stream: RelayStream,
        admission: Admission,
        request: Request,
    ) -> io::Result<()> {
        let version = match &request {
            Request::Host { version, .. }
            | Request::Accept { version, .. }
            | Request::Join { version, .. } => *version,
            Request::Alive => return Ok(()),
        };
        if version != VERSION {
            return reply(&mut stream, &Reply::Outdated { version: VERSION }).await;
        }
        match request {
            Request::Host { room, secret, .. } => self.host(stream, admission, room, secret).await,
            Request::Accept {
                room,
                secret,
                ticket,
                ..
            } => self.accept(stream, admission, room, secret, ticket).await,
            Request::Join { room, .. } => {
                let result = self.join(stream, room).await;
                drop(admission);
                result
            }
            Request::Alive => Ok(()),
        }
    }

    fn new_room(&self, state: &State) -> Option<String> {
        for (low, high) in [
            (1_000u32, 9_999u32),
            (100_000, 999_999),
            (10_000_000, 99_999_999),
        ] {
            for _ in 0..32 {
                let room = rand::random_range(low..=high).to_string();
                if !state.rooms.contains_key(&room) {
                    return Some(room);
                }
            }
        }
        None
    }

    async fn host(
        self: Arc<Self>,
        mut stream: RelayStream,
        admission: Admission,
        requested: Option<String>,
        secret: String,
    ) -> io::Result<()> {
        if !valid_secret(&secret) || requested.as_deref().is_some_and(|room| !valid_room(room)) {
            return reply(&mut stream, &Reply::Unknown).await;
        }
        let (tx, mut rx) = mpsc::channel(8);
        let weak = tx.downgrade();
        let attached = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.next += 1;
            let id = state.next;
            let owned = state
                .rooms
                .values()
                .filter(|room| room.owner == admission.address)
                .count();
            let can_create =
                state.rooms.len() < self.limits.rooms && owned < self.limits.rooms_per_address;
            match requested {
                Some(room) => match state.rooms.get_mut(&room) {
                    Some(existing) if same_secret(&existing.secret, &secret) => {
                        existing.control = Some((id, tx));
                        existing.owner = admission.address;
                        Ok((room, id))
                    }
                    Some(_) => Err(Reply::Taken),
                    None if can_create => {
                        let generation = state.new_generation();
                        state.rooms.insert(
                            room.clone(),
                            Room {
                                secret,
                                owner: admission.address,
                                control: Some((id, tx)),
                                pending: 0,
                                pipes: 0,
                                generation,
                            },
                        );
                        Ok((room, id))
                    }
                    None => Err(Reply::Limited),
                },
                None if can_create => match self.new_room(&state) {
                    Some(room) => {
                        let generation = state.new_generation();
                        state.rooms.insert(
                            room.clone(),
                            Room {
                                secret,
                                owner: admission.address,
                                control: Some((id, tx)),
                                pending: 0,
                                pipes: 0,
                                generation,
                            },
                        );
                        Ok((room, id))
                    }
                    None => Err(Reply::Limited),
                },
                None => Err(Reply::Limited),
            }
        };
        let (room, id) = match attached {
            Ok(attached) => attached,
            Err(answer) => return reply(&mut stream, &answer).await,
        };
        let end = if reply(&mut stream, &Reply::Hosting { room: room.clone() })
            .await
            .is_err()
        {
            End::Lost
        } else {
            let (mut reader, mut writer) = tokio::io::split(stream);
            let reading = async {
                loop {
                    match timeout(CONTROL_SILENCE, read_frame::<_, Request>(&mut reader)).await {
                        Ok(Ok(Request::Alive)) => {
                            if let Some(tx) = weak.upgrade() {
                                let _ = tx.try_send(Reply::Alive);
                            }
                        }
                        Ok(Err(error)) if error.kind() == io::ErrorKind::UnexpectedEof => {
                            return End::Closed;
                        }
                        _ => return End::Lost,
                    }
                }
            };
            let writing = async {
                while let Some(message) = rx.recv().await {
                    if !matches!(
                        timeout(WRITE, write_frame(&mut writer, &message)).await,
                        Ok(Ok(()))
                    ) {
                        return End::Lost;
                    }
                }
                End::Replaced
            };
            tokio::select! { end = reading => end, end = writing => end }
        };
        self.detach(&room, id, end);
        drop(admission);
        Ok(())
    }

    fn detach(self: &Arc<Self>, room: &str, id: u64, end: End) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(existing) = state.rooms.get_mut(room) else {
            return;
        };
        if existing
            .control
            .as_ref()
            .is_none_or(|(current, _)| *current != id)
        {
            return;
        }
        existing.control = None;
        match end {
            End::Closed => {
                state.rooms.remove(room);
            }
            End::Replaced => {}
            End::Lost => {
                let server = self.clone();
                let room = room.to_owned();
                let grace = self.limits.grace;
                tokio::spawn(async move {
                    sleep(grace).await;
                    let mut state = server.state.lock().unwrap_or_else(|e| e.into_inner());
                    if state
                        .rooms
                        .get(&room)
                        .is_some_and(|existing| existing.control.is_none())
                    {
                        state.rooms.remove(&room);
                    }
                });
            }
        }
    }

    async fn join(self: Arc<Self>, mut stream: RelayStream, room: String) -> io::Result<()> {
        if !valid_room(&room) {
            return reply(&mut stream, &Reply::Unknown).await;
        }
        let ticket = rand::random::<u64>();
        let (deliver, delivered) = oneshot::channel();
        let announced = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let limits = &self.limits;
            match state.rooms.get_mut(&room) {
                None => Err(Reply::Unknown),
                Some(existing) => match &existing.control {
                    None => Err(Reply::Away),
                    Some(_)
                        if existing.pending >= limits.pending_per_room
                            || existing.pipes >= limits.pipes_per_room =>
                    {
                        Err(Reply::Limited)
                    }
                    Some((_, tx)) => {
                        let generation = existing.generation;
                        if tx.try_send(Reply::Incoming { ticket }).is_ok() {
                            existing.pending += 1;
                            state.tickets.insert(
                                ticket,
                                Ticket {
                                    room: room.clone(),
                                    deliver,
                                },
                            );
                            Ok(generation)
                        } else {
                            Err(Reply::Away)
                        }
                    }
                },
            }
        };
        let generation = match announced {
            Ok(generation) => generation,
            Err(answer) => return reply(&mut stream, &answer).await,
        };
        let host = timeout(self.limits.accept, delivered).await;
        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.tickets.remove(&ticket);
            state.leave_pending(&room, generation);
        }
        let Ok(Ok((mut host, host_admission))) = host else {
            return reply(&mut stream, &Reply::Away).await;
        };
        let reserved = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.take_pipe(&room, generation, self.limits.pipes_per_room)
        };
        match reserved {
            Pipe::Taken => {}
            Pipe::Full => return reply(&mut stream, &Reply::Limited).await,
            Pipe::Gone => return reply(&mut stream, &Reply::Away).await,
        }
        let paired = match reply(&mut host, &Reply::Paired).await {
            Ok(()) => reply(&mut stream, &Reply::Paired).await,
            Err(error) => Err(error),
        };
        if let Err(error) = paired {
            self.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .release_pipe(&room, generation);
            return Err(error);
        }
        let guest_liveness = stream.liveness();
        let host_liveness = host.liveness();
        let (guest_read, guest_write) = tokio::io::split(stream);
        let (host_read, host_write) = tokio::io::split(host);
        let limits = self.limits.clone();
        tokio::select! {
            _ = pump(guest_read, host_write, guest_liveness, &limits) => {}
            _ = pump(host_read, guest_write, host_liveness, &limits) => {}
        }
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .release_pipe(&room, generation);
        drop(host_admission);
        Ok(())
    }

    async fn accept(
        self: Arc<Self>,
        mut stream: RelayStream,
        admission: Admission,
        room: String,
        secret: String,
        ticket: u64,
    ) -> io::Result<()> {
        let ticket = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let authorized = state.tickets.get(&ticket).is_some_and(|pending| {
                pending.room == room
                    && state
                        .rooms
                        .get(&room)
                        .is_some_and(|existing| same_secret(&existing.secret, &secret))
            });
            if authorized {
                state.tickets.remove(&ticket)
            } else {
                None
            }
        };
        match ticket {
            Some(ticket) => {
                if let Err((mut stream, _)) = ticket.deliver.send((stream, admission)) {
                    return reply(&mut stream, &Reply::Unknown).await;
                }
                Ok(())
            }
            None => reply(&mut stream, &Reply::Unknown).await,
        }
    }
}

async fn reply(stream: &mut RelayStream, message: &Reply) -> io::Result<()> {
    timeout(WRITE, write_frame(stream, message)).await?
}

async fn pump(
    mut from: ReadHalf<RelayStream>,
    mut to: WriteHalf<RelayStream>,
    liveness: Option<Arc<ws::Liveness>>,
    limits: &Limits,
) -> io::Result<()> {
    let mut buffer = vec![0; 16 * 1024];
    let rate = limits.bytes_per_second.max(1) as f64;
    let mut allowance = rate;
    let mut last = Instant::now();
    loop {
        let read = match timeout(limits.idle, from.read(&mut buffer)).await {
            Ok(read) => read?,
            Err(_)
                if liveness
                    .as_ref()
                    .is_some_and(|liveness| !liveness.quiet_for(limits.idle)) =>
            {
                continue;
            }
            Err(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "A outra ponta parou de responder",
                ));
            }
        };
        if read == 0 {
            return Ok(());
        }
        let now = Instant::now();
        allowance = (allowance + now.duration_since(last).as_secs_f64() * rate).min(rate);
        last = now;
        allowance -= read as f64;
        if allowance < 0.0 {
            sleep(Duration::from_secs_f64(-allowance / rate)).await;
        }
        timeout(limits.idle, async {
            to.write_all(&buffer[..read]).await?;
            to.flush().await
        })
        .await??;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn test_server(limits: Limits) -> Arc<Server> {
        Arc::new(Server {
            limits,
            tls: None,
            state: Mutex::new(State::default()),
        })
    }

    fn add_room(
        server: &Arc<Server>,
        room: &str,
        secret: &str,
        id: u64,
        control: mpsc::Sender<Reply>,
    ) -> u64 {
        let mut state = server.state.lock().unwrap();
        let generation = state.new_generation();
        state.rooms.insert(
            room.to_owned(),
            Room {
                secret: secret.to_owned(),
                owner: IpAddr::V4(Ipv4Addr::LOCALHOST),
                control: Some((id, control)),
                pending: 0,
                pipes: 0,
                generation,
            },
        );
        generation
    }

    fn room_pending(server: &Arc<Server>, room: &str) -> usize {
        let state = server.state.lock().unwrap();
        state.rooms.get(room).map_or(0, |existing| existing.pending)
    }

    #[tokio::test]
    async fn a_timed_out_join_does_not_decrement_a_recreated_room() {
        let server = test_server(Limits {
            accept: Duration::from_millis(50),
            ..Limits::default()
        });
        let (control, mut incoming) = mpsc::channel(8);
        add_room(&server, "4821", "segredo", 1, control);
        let (guest, _peer) = tokio::io::duplex(64);
        let joining = tokio::spawn(
            server
                .clone()
                .join(RelayStream::Duplex(guest), "4821".to_owned()),
        );
        assert!(matches!(
            incoming.recv().await,
            Some(Reply::Incoming { .. })
        ));
        server.detach("4821", 1, End::Closed);
        let (control, _incoming) = mpsc::channel(8);
        let generation = add_room(&server, "4821", "segredo", 2, control);
        assert!(generation > 1);
        assert!(joining.await.unwrap().is_ok());
        assert_eq!(room_pending(&server, "4821"), 0);
        assert_eq!(server.stats().pipes, 0);
    }

    #[tokio::test]
    async fn guests_that_arrive_together_do_not_exceed_the_pipe_limit() {
        let server = test_server(Limits {
            accept: Duration::from_secs(5),
            pipes_per_room: 1,
            ..Limits::default()
        });
        let (control, mut incoming) = mpsc::channel(8);
        add_room(&server, "4821", "segredo", 1, control);
        let (guest_a, mut peer_a) = tokio::io::duplex(64);
        let (guest_b, mut peer_b) = tokio::io::duplex(64);
        let a = tokio::spawn(
            server
                .clone()
                .join(RelayStream::Duplex(guest_a), "4821".to_owned()),
        );
        let b = tokio::spawn(
            server
                .clone()
                .join(RelayStream::Duplex(guest_b), "4821".to_owned()),
        );
        let mut tickets = Vec::new();
        while tickets.len() < 2 {
            match incoming.recv().await {
                Some(Reply::Incoming { ticket }) => tickets.push(ticket),
                other => panic!("aviso inesperado para o anfitrião: {other:?}"),
            }
        }
        let mut host_peers = Vec::new();
        for ticket in tickets {
            let (host, peer) = tokio::io::duplex(64);
            host_peers.push(peer);
            let admission = server.admit(IpAddr::V4(Ipv4Addr::LOCALHOST)).unwrap();
            server
                .clone()
                .accept(
                    RelayStream::Duplex(host),
                    admission,
                    "4821".to_owned(),
                    "segredo".to_owned(),
                    ticket,
                )
                .await
                .unwrap();
        }
        let first = timeout(Duration::from_secs(10), read_frame::<_, Reply>(&mut peer_a))
            .await
            .unwrap()
            .unwrap();
        let second = timeout(Duration::from_secs(10), read_frame::<_, Reply>(&mut peer_b))
            .await
            .unwrap()
            .unwrap();
        let paired = [first, second]
            .iter()
            .filter(|reply| **reply == Reply::Paired)
            .count();
        assert_eq!(paired, 1);
        assert_eq!(server.stats().pipes, 1);
        assert_eq!(room_pending(&server, "4821"), 0);
        a.abort();
        b.abort();
    }

    #[test]
    fn secrets_compare_in_constant_time_shape() {
        assert!(same_secret("abc", "abc"));
        assert!(!same_secret("abc", "abd"));
        assert!(!same_secret("abc", "abcd"));
    }

    #[tokio::test]
    async fn control_frames_roundtrip_and_reject_oversized_input() {
        let (mut a, mut b) = tokio::io::duplex(MAX_CONTROL * 2);
        write_frame(
            &mut a,
            &Request::Join {
                version: VERSION,
                room: "4821".into(),
            },
        )
        .await
        .unwrap();
        let request: Request = read_frame(&mut b).await.unwrap();
        assert_eq!(
            request,
            Request::Join {
                version: VERSION,
                room: "4821".into()
            }
        );
        a.write_u32(MAX_CONTROL as u32 + 1).await.unwrap();
        assert!(read_frame::<_, Request>(&mut b).await.is_err());
    }

    #[tokio::test]
    async fn stalled_tls_handshake_times_out_and_releases_connection_slot() {
        let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        let acceptor = tls::acceptor_from_pem(
            cert.cert.pem().as_bytes(),
            cert.signing_key.serialize_pem().as_bytes(),
        )
        .unwrap();
        let server = Arc::new(Server {
            limits: Limits::default(),
            tls: Some(acceptor),
            state: Mutex::new(State::default()),
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let _stalled_client = TcpStream::connect(addr).await.unwrap();
        let (tcp, peer) = listener.accept().await.unwrap();
        let admission = server.admit(peer.ip().to_canonical()).unwrap();
        assert_eq!(server.stats().connections, 1);
        let result = server
            .clone()
            .handle_with_timeout(tcp, admission, Duration::from_millis(50))
            .await;
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert_eq!(server.stats().connections, 0);
    }
}
