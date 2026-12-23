use std::{
    net::SocketAddr,
    process::Stdio,
    sync::{Mutex as StdMutex, OnceLock},
};

type Pems = (Vec<u8>, Vec<u8>);
static PEMS: OnceLock<StdMutex<HashMap<usize, Pems>>> = OnceLock::new();

pub(crate) fn remember(acceptor: &TlsAcceptor, cert: &[u8], key: &[u8]) {
    let id = Arc::as_ptr(acceptor.config()) as usize;
    PEMS.get_or_init(Default::default)
        .lock()
        .unwrap()
        .insert(id, (cert.to_vec(), key.to_vec()));
}

struct Blood {
    _process: tokio::process::Child,
    tcp: SocketAddr,
    web: SocketAddr,
}

#[derive(Default)]
pub(crate) struct Outside {
    config: StdMutex<Option<ws::Config>>,
    blood: tokio::sync::OnceCell<Blood>,
}

fn free() -> SocketAddr {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
}

async fn launch(server: &Server) -> Blood {
    sleep(Duration::from_millis(50)).await;
    let (tcp, web) = (free(), free());
    let mut command =
        tokio::process::Command::new(std::env::var("BLOOD_RELAY").expect("defina BLOOD_RELAY"));
    command
        .args(["--listen", &tcp.to_string(), "--ws-listen", &web.to_string()])
        .env(
            "ROOMS_PER_ADDRESS",
            server.limits.rooms_per_address.to_string(),
        )
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if let Some(config) = server.outside.config.lock().unwrap().clone() {
        for origin in config.origins {
            command.args(["--ws-origin", &origin]);
        }
    }
    if let Some(acceptor) = &server.tls {
        let id = Arc::as_ptr(acceptor.config()) as usize;
        let (cert, key) = PEMS.get().unwrap().lock().unwrap()[&id].clone();
        let folder = std::env::temp_dir().join(format!("blood-relay-{}-{}", std::process::id(), tcp.port()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("cert.pem"), cert).unwrap();
        std::fs::write(folder.join("key.pem"), key).unwrap();
        command.arg("--tls-cert").arg(folder.join("cert.pem"));
        command.arg("--tls-key").arg(folder.join("key.pem"));
    }
    let process = command.spawn().unwrap();
    for _ in 0..200 {
        if TcpStream::connect(web).await.is_ok() {
            break;
        }
        sleep(Duration::from_millis(10)).await;
    }
    Blood {
        _process: process,
        tcp,
        web,
    }
}

async fn tunnel(server: Arc<Server>, listener: TcpListener, web: bool) {
    let blood = server.outside.blood.get_or_init(|| launch(&server)).await;
    let target = if web { blood.web } else { blood.tcp };
    let mut open = tokio::task::JoinSet::new();
    while let Ok((mut inbound, _)) = listener.accept().await {
        open.spawn(async move {
            if let Ok(mut outbound) = TcpStream::connect(target).await {
                let _ = inbound.set_nodelay(true);
                let _ = outbound.set_nodelay(true);
                let _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await;
            }
        });
    }
}
