use std::{fs, io::Cursor, path::PathBuf};
use sync2gether_core::remux::{MkvRemuxer, init_from_mkv, mux_mkv_segment, scan_mkv_keyframes, scan_mp4_keyframes};

fn list(name: &str, keys: Option<Vec<f64>>) {
    match keys {
        Some(keys) => println!("{name} {}", serde_json::to_string(&keys).unwrap()),
        None => println!("{name} none"),
    }
}

fn result(out: &Option<PathBuf>, name: &str, bytes: Result<Vec<u8>, String>) {
    match bytes {
        Ok(bytes) => {
            println!("{name} {} {}", bytes.len(), blake3::hash(&bytes).to_hex());
            if let Some(out) = out { fs::write(out.join(name), bytes).unwrap(); }
        }
        Err(error) => println!("{name} failed: {error}"),
    }
}

fn dump(bytes: Vec<u8>, out: &Option<PathBuf>) {
    list("mkv-keys", scan_mkv_keyframes(&mut Cursor::new(&bytes)));
    list("mp4-keys", scan_mp4_keyframes(&mut Cursor::new(&bytes)));
    let mut film = match MkvRemuxer::open(Cursor::new(&bytes)) {
        Ok(film) => film,
        Err(error) => return println!("refused {}", serde_json::to_string(&error).unwrap()),
    };
    let mse = film.web_stream_mse();
    println!("mse {}", serde_json::to_string(&mse).unwrap());
    println!("skipped {}", serde_json::to_string(film.skipped_audio_codecs()).unwrap());
    result(out, "index", Ok(film.encoded_index()));
    let tracks: Vec<u8> = (0..=mse.audio_tracks.len() as u8).chain([255]).collect();
    for track in tracks {
        result(out, &format!("init-{track}"), film.init_segment(track));
        for segment in 0..=mse.segments.min(20) {
            result(out, &format!("segment-{track}-{segment}"), film.media_segment(track, segment));
        }
    }
    for audio in [false, true] {
        result(out, &format!("whole-init-{audio}"), init_from_mkv(&bytes, audio));
        for (n, (origin, start, end, transcoded)) in [(0.0, 0.0, None, false), (0.0, 2.0, Some(6.0), false), (1.0, 4.01, Some(8.0), true), (0.0, 900.0, None, true)].into_iter().enumerate() {
            result(out, &format!("whole-{audio}-{n}"), mux_mkv_segment(&bytes, 7, origin, start, end, audio, transcoded));
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args[0] == "--each" {
        for path in &args[1..] {
            println!("# {}", path.rsplit('/').next().unwrap());
            let bytes = fs::read(path).unwrap();
            let done = std::panic::catch_unwind(|| dump(bytes, &None));
            if done.is_err() { println!("panicked"); }
        }
    } else {
        dump(fs::read(&args[0]).unwrap(), &args.get(1).map(PathBuf::from));
    }
}
