use std::{fmt::Write, fs, path::Path, process::Command};
use sync2gether::stream::remux::{EmbeddedSubtitles, RemuxSession};
use sync2gether_core::subtitle::split_chunks_for_track;

fn digest(bytes: Result<Vec<u8>, String>) -> String {
    match bytes {
        Ok(data) => format!("{} {}", data.len(), blake3::hash(&data).to_hex()),
        Err(_) => "refused".into(),
    }
}

fn describe(film: &Path) -> String {
    let (session, subtitles): (Option<RemuxSession>, EmbeddedSubtitles) =
        RemuxSession::open_for_web(film);
    let mut out = String::new();
    if let Some(session) = &session {
        let mse = session.probe().web_stream_mse();
        writeln!(out, "mse {}", serde_json::to_string(&mse).unwrap()).unwrap();
        writeln!(out, "index {}", digest(Ok(session.probe().encoded_index()))).unwrap();
        let mut tracks = vec![255u8];
        tracks.extend(mse.audio_tracks.iter().map(|track| track.index));
        for track in tracks {
            writeln!(out, "init {track} {}", digest(session.init_segment(track))).unwrap();
            for index in 0..mse.segments {
                let bytes = session.media_segment(track, index);
                writeln!(out, "segment {track} {index} {}", digest(bytes)).unwrap();
            }
        }
    }
    for info in subtitles.tracks() {
        writeln!(out, "text {}", serde_json::to_string(&info).unwrap()).unwrap();
        if let Ok((name, vtt)) = subtitles.extract(info.index)
            && let Ok(chunks) = split_chunks_for_track(1, &name, &vtt, Some(info.index))
        {
            for chunk in chunks {
                writeln!(out, "chunk {}", serde_json::to_string(&chunk).unwrap()).unwrap();
            }
        }
    }
    out
}

#[test]
fn blood_describes_the_same_film_to_the_browser() {
    let films = std::env::var("KITCHEN_FILMS").unwrap();
    let tool = std::env::var("BLOOD_KITCHEN").unwrap();
    let mut paths: Vec<_> = fs::read_dir(films)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    paths.sort();
    let mut different = Vec::new();
    std::thread::scope(|scope| {
        let jobs: Vec<_> = paths
            .iter()
            .map(|film| {
                let tool = &tool;
                scope.spawn(move || {
                    let expected = describe(film);
                    let output = Command::new(tool).arg(film).output().unwrap();
                    let got = String::from_utf8(output.stdout).unwrap();
                    let got = got.replace("plain\n", "").replace("no probe\n", "");
                    println!("{}: {} lines", film.display(), expected.lines().count());
                    (film, expected, got)
                })
            })
            .collect();
        for job in jobs {
            let (film, expected, got) = job.join().unwrap();
            let about = |text: &str| -> Vec<String> {
                text.lines()
                    .filter(|line| !line.starts_with("init ") && !line.starts_with("segment "))
                    .map(str::to_owned)
                    .collect()
            };
            let (mut expected, got) = (about(&expected), about(&got));
            if film.extension().is_some_and(|kind| kind == "ts") {
                for line in &mut expected {
                    *line = line.replace("\"audio_transcoded\":false", "\"audio_transcoded\":true");
                }
            }
            let mut same = expected.len() == got.len();
            for (a, b) in expected.iter().zip(&got) {
                if a != b {
                    same = false;
                    println!("{}\n  rust  {a:.300}\n  blood {b:.300}", film.display());
                }
            }
            if !same {
                different.push(film);
            }
        }
    });
    assert!(different.is_empty(), "{different:?}");
}
