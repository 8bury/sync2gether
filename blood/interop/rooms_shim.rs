use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, BufReader};

fn blood_reason(word: &str) -> String {
    let e = &crate::i18n::text().errors;
    match word {
        "outdated" => e.outdated,
        "too_many_attempts" => e.too_many_attempts,
        "no_room" => e.no_room,
        "wrong_code" => e.wrong_code,
        "relay_busy" => e.relay_busy,
        "host_unreachable" => e.host_unreachable,
        "connection_not_accepted" => e.connection_not_accepted,
        "room_closed_by_host" => e.room_closed_by_host,
        "tls_error" => e.tls_error,
        "room_refused" => e.room_refused,
        "request_refused" => e.request_refused,
        "join_failed" => e.join_failed,
        "room_closed_or_busy" => e.room_closed_or_busy,
        other => panic!("motivo desconhecido: {other}"),
    }
    .into()
}

pub(crate) async fn blood(
    args: Vec<String>,
    ca: Option<Vec<u8>>,
    listener: Option<TcpListener>,
    events: mpsc::Sender<Event>,
) {
    let desk = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let control = desk.local_addr().unwrap();
    let mut command =
        tokio::process::Command::new(std::env::var("BLOOD_TALKER").expect("defina BLOOD_TALKER"));
    command
        .arg(control.to_string())
        .args(args)
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if let Some(pem) = ca {
        let path = std::env::temp_dir().join(format!("blood-ca-{}-{}", std::process::id(), control.port()));
        std::fs::write(&path, pem).unwrap();
        command.env("TALKER_CA", path);
    }
    let _process = command.spawn().unwrap();
    let (line, _) = timeout(Duration::from_secs(5), desk.accept()).await.unwrap().unwrap();
    let (read, mut write) = line.into_split();
    let mut lines = BufReader::new(read).lines();
    let ready = lines.next_line().await.unwrap().unwrap();
    let port: u16 = ready.strip_prefix("ready ").unwrap().parse().unwrap();
    let mut tunnels = tokio::task::JoinSet::new();
    let mut outgoing: Option<mpsc::Receiver<Message>> = None;
    let mut decision: Option<(u64, tokio::sync::oneshot::Receiver<bool>)> = None;
    let mut leaving = false;
    let (forward, mut queue) = mpsc::unbounded_channel::<Event>();
    let forwarder = async move {
        while let Some(event) = queue.recv().await {
            if events.send(event).await.is_err() {
                break;
            }
        }
    };
    let speaking = async move {
    loop {
        let accept = async {
            match &listener {
                Some(listener) => listener.accept().await,
                None => std::future::pending().await,
            }
        };
        let next = async {
            match &mut outgoing {
                Some(receiver) => receiver.recv().await,
                None => std::future::pending().await,
            }
        };
        let decided = async {
            match &mut decision {
                Some((_, receiver)) => receiver.await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            accepted = accept => {
                let (mut outside, _) = accepted.unwrap();
                tunnels.spawn(async move {
                    let mut inside = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut outside, &mut inside).await;
                });
            }
            message = next => {
                let order = match message {
                    Some(Message::Bye) => {
                        outgoing = None;
                        leaving = true;
                        "leave\n".into()
                    }
                    Some(message) => format!("send {}\n", serde_json::to_string(&message).unwrap()),
                    None => {
                        outgoing = None;
                        "drop\n".into()
                    }
                };
                let _ = write.write_all(order.as_bytes()).await;
            }
            answer = decided => {
                let (id, _) = decision.take().unwrap();
                let word = if matches!(answer, Ok(true)) { "yes" } else { "no" };
                let _ = write.write_all(format!("{word} {id}\n").as_bytes()).await;
            }
            line = lines.next_line() => {
                let Ok(Some(line)) = line else {
                    if leaving { let _ = forward.send(Event::Disconnected); }
                    return;
                };
                let (word, rest) = line.split_once(' ').unwrap_or((&line, ""));
                let event = match word {
                    "asked" => {
                        let parts: Vec<_> = rest.split(' ').collect();
                        let id = parts[0].parse().unwrap();
                        let (reply, receiver) = tokio::sync::oneshot::channel();
                        decision = Some((id, receiver));
                        Event::ApprovalRequested { id, name: parts[1].into(), address: parts[2].parse().unwrap(), reply }
                    }
                    "decided" => {
                        decision = None;
                        Event::ApprovalFinished { id: rest.parse().unwrap() }
                    }
                    "waiting" => Event::WaitingApproval,
                    "rejected" => Event::Rejected(blood_reason(rest)),
                    "code" => Event::RoomCode(rest.into()),
                    "offline" => Event::RelayOffline,
                    "wrong" => Event::WrongCode,
                    "name" => Event::PeerName(rest.into()),
                    "connected" => {
                        let (sender, receiver) = mpsc::channel(OUTGOING);
                        outgoing = Some(receiver);
                        Event::Connected(sender)
                    }
                    "message" => Event::Message(Box::new(serde_json::from_str(rest).unwrap()), Instant::now()),
                    "lost" => { outgoing = None; Event::Disconnected }
                    "left" => { outgoing = None; Event::PeerLeft }
                    "error" => Event::Error(blood_reason(rest)),
                    "undiscoverable" => Event::DiscoveryUnavailable,
                    other => panic!("evento desconhecido: {other}"),
                };
                let _ = forward.send(event);
            }
        }
    }
    };
    tokio::join!(forwarder, speaking);
}
