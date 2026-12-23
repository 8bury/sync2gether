use std::{
    fs,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::Arc,
    time::Duration,
};
use sync2gether::{
    protocol::WebStreamAnswer,
    stream::{CHUNK_SIZE, ChunkIndex, StreamEvent, StreamPhase, guest, webrtc},
};
use tokio::{sync::mpsc, time::timeout};

const LIMIT: Duration = Duration::from_secs(40);

struct Place {
    dir: PathBuf,
    film: PathBuf,
    size: usize,
}

fn place(name: &str) -> Place {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(".cache/{name}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let film = dir.join("film.mkv");
    let size = CHUNK_SIZE as usize * 120 + 777;
    let data: Vec<u8> = (0..size)
        .map(|i| ((i.wrapping_mul(31) ^ (i >> 7)) & 0xff) as u8)
        .collect();
    fs::write(&film, data).unwrap();
    Place { dir, film, size }
}

fn blood(place: &Place, role: &str, target: PathBuf) -> Child {
    Command::new(std::env::var("BLOOD_CARRIER").unwrap())
        .arg(role)
        .arg(target)
        .arg(place.dir.join("offer"))
        .arg(place.dir.join("answer"))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap()
}

async fn finish(child: Child) -> std::process::Output {
    tokio::task::spawn_blocking(move || child.wait_with_output())
        .await
        .unwrap()
        .unwrap()
}

async fn appears(path: PathBuf) -> String {
    timeout(LIMIT, async {
        loop {
            if let Ok(text) = fs::read_to_string(&path)
                && !text.is_empty()
            {
                return text;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rust_guest_watches_a_blood_host() {
    let place = place("blood-host");
    let (offer, pending) =
        guest::prepare_offer(1, false, true, Some(place.dir.join("cache")), None)
            .await
            .unwrap();
    let host = blood(&place, "host", place.film.clone());
    fs::write(place.dir.join("offer.part"), &offer.sdp).unwrap();
    fs::rename(place.dir.join("offer.part"), place.dir.join("offer")).unwrap();
    let answer: WebStreamAnswer =
        serde_json::from_str(&appears(place.dir.join("answer")).await).unwrap();
    assert!(answer.valid());
    let (tx, mut rx) = mpsc::channel(64);
    let task = pending.connect(answer, tx);
    let mut kept = None;
    timeout(LIMIT, async {
        loop {
            match rx.recv().await.unwrap() {
                StreamEvent::Ready { cache, proxy, .. } => kept = Some((cache, proxy)),
                StreamEvent::Telemetry { telemetry, .. }
                    if telemetry.phase == StreamPhase::Complete =>
                {
                    assert_eq!(telemetry.cached_bytes, place.size as u64);
                    break;
                }
                StreamEvent::Failed { error, .. } => panic!("{error}"),
                StreamEvent::Disconnected { reason, .. } => panic!("{reason}"),
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    let output = finish(host).await;
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "ended");
    task.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_blood_guest_watches_a_rust_host() {
    let place = place("blood-guest");
    let guest = blood(&place, "guest", place.dir.join("cache"));
    let offer = appears(place.dir.join("offer")).await;
    let (media, index) = ChunkIndex::compute_file(&place.film, CHUNK_SIZE).unwrap();
    let (sdp, host) =
        webrtc::prepare_raw(&offer, place.film.clone(), Arc::new(index), 60.0, false, true)
            .await
            .unwrap();
    let answer = WebStreamAnswer {
        id: 1,
        sdp,
        media,
        file_name: "clip.mkv".into(),
        duration: 60.0,
        chunk_size: host.chunk_size(),
        hash_table_digest: host.digest().to_owned(),
        mse: None,
        subtitle_tracks: vec![],
    };
    let (tx, mut rx) = mpsc::channel(256);
    let task = host.run(1, tx);
    fs::write(place.dir.join("answer.part"), serde_json::to_string(&answer).unwrap()).unwrap();
    fs::rename(place.dir.join("answer.part"), place.dir.join("answer")).unwrap();
    let output = finish(guest).await;
    let said = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(said.contains(&format!("complete {}", place.size)), "{said}");
    timeout(LIMIT, async {
        loop {
            match rx.recv().await {
                Some(StreamEvent::Ended { .. }) | None => break,
                Some(StreamEvent::Failed { error, .. }) => panic!("{error}"),
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    task.abort();
}
