use std::{
    collections::VecDeque,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use str0m::{
    Candidate, Event, Input, Output, Rtc,
    change::SdpAnswer,
    net::{Protocol, Receive},
};
use sync2gether::stream::{
    CHUNK_SIZE, ChunkIndex,
    ffmpeg::{self, Ffmpeg},
    remux::{RemuxSession, TextSubtitleCodec},
    webrtc,
};
use sync2gether_core::{
    datachannel::{self, Assembly, Item, Request, decode_mse_index},
    remux::scan_mp4_keyframes,
};
use tokio::{net::UdpSocket, sync::mpsc};

fn cache_dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".cache/remux-test");
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn has_ffmpeg_cli() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn generate_mkv(path: &Path) {
    let status = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=24",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=880:sample_rate=48000",
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-map",
            "2:a:0",
            "-t",
            "12",
            "-c:v",
            "libx264",
            "-profile:v",
            "baseline",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "48",
            "-c:a:0",
            "ac3",
            "-b:a:0",
            "192k",
            "-metadata:s:a:0",
            "language=por",
            "-metadata:s:a:0",
            "title=Portugues",
            "-disposition:a:0",
            "default",
            "-c:a:1",
            "ac3",
            "-b:a:1",
            "192k",
            "-metadata:s:a:1",
            "language=eng",
            "-metadata:s:a:1",
            "title=English",
            "-disposition:a:1",
            "0",
        ])
        .arg(path)
        .status()
        .expect("falha ao executar ffmpeg");
    assert!(status.success(), "ffmpeg falhou ao gerar fixture MKV");
}

fn generate_native_mp4(path: &Path) {
    let status = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=24",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-t",
            "4",
            "-c:v",
            "libx264",
            "-profile:v",
            "baseline",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "24",
            "-c:a",
            "aac",
            "-b:a",
            "96k",
        ])
        .arg(path)
        .status()
        .expect("falha ao executar ffmpeg");
    assert!(status.success(), "ffmpeg falhou ao gerar fixture MP4");
}

fn contains_box(bytes: &[u8], fourcc: &[u8; 4]) -> bool {
    bytes.windows(4).any(|w| w == fourcc)
}

fn find_tfdt_values(bytes: &[u8]) -> Vec<u64> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 16 <= bytes.len() {
        if &bytes[i + 4..i + 8] == b"tfdt" {
            let size = u32::from_be_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
            if size >= 16 && i + size <= bytes.len() {
                let version = bytes[i + 8];
                if version == 1 && size >= 20 {
                    out.push(u64::from_be_bytes(
                        bytes[i + 12..i + 20].try_into().unwrap(),
                    ));
                } else if version == 0 {
                    out.push(u64::from(u32::from_be_bytes(
                        bytes[i + 12..i + 16].try_into().unwrap(),
                    )));
                }
            }
        }
        i += 1;
    }
    out
}

#[test]
fn missing_ffmpeg_libraries_fail_cleanly_without_panic() {
    let err = Ffmpeg::load_from_dir(Some(Path::new("/nonexistent/ffmpeg-dir")))
        .expect_err("diretório inexistente deve falhar");
    assert!(!err.is_empty());
}

#[test]
fn mkv_with_ac3_remuxes_keyframe_segments_and_switches_audio_track() {
    if !has_ffmpeg_cli() || !ffmpeg::is_available() {
        return;
    }
    let dir = cache_dir();
    let mkv = dir.join("sample-ac3.mkv");
    generate_mkv(&mkv);

    let session = RemuxSession::open(&mkv)
        .expect("RemuxSession::open falhou")
        .expect("MKV com AC-3 deve ativar remux MSE");
    let probe = session.probe();
    assert!(probe.needs_remux);
    assert_eq!(probe.audio_streams.len(), 2);
    assert_eq!(probe.default_audio, Some(0));
    assert_eq!(probe.audio_streams[0].info.codec, "ac3");
    assert_eq!(probe.audio_streams[0].info.language.as_deref(), Some("por"));
    assert_eq!(probe.audio_streams[1].info.language.as_deref(), Some("eng"));

    let mse = probe.web_stream_mse();
    assert!(mse.valid());
    assert!(mse.mime.contains("avc1."));
    assert!(mse.mime.contains("mp4a.40.2"));
    assert!(mse.audio_transcoded);
    assert!(mse.segments >= 2);

    let decoded = decode_mse_index(&probe.encoded_index()).unwrap();
    assert_eq!(decoded.len(), mse.segments as usize);
    assert_eq!(decoded[0].start_ms, 0);
    for pair in decoded.windows(2) {
        assert!(pair[1].start_ms > pair[0].start_ms);
    }

    let init0 = session.init_segment(0).unwrap();
    assert!(contains_box(&init0, b"ftyp"));
    assert!(contains_box(&init0, b"moov"));

    let seg0 = session.media_segment(0, 0).unwrap();
    assert!(contains_box(&seg0, b"moof"));
    assert!(contains_box(&seg0, b"mdat"));
    assert!(!contains_box(&seg0, b"ftyp"));

    let last = mse.segments - 1;
    let seg_last = session.media_segment(0, last).unwrap();
    assert!(contains_box(&seg_last, b"moof"));
    assert!(contains_box(&seg_last, b"mdat"));
    let tfdts = find_tfdt_values(&seg_last);
    assert!(!tfdts.is_empty());
    assert!(
        tfdts.iter().all(|&v| v > 0),
        "segmento posterior deve manter tfdt > 0, obtido {tfdts:?}"
    );

    let init1 = session.init_segment(1).unwrap();
    assert!(contains_box(&init1, b"ftyp"));
    assert!(contains_box(&init1, b"moov"));
    let seg1 = session.media_segment(1, 0).unwrap();
    assert!(contains_box(&seg1, b"moof"));
    assert!(contains_box(&seg1, b"mdat"));

    assert!(session.media_segment(0, mse.segments + 5).is_err());

    let mp4 = dir.join("native.mp4");
    generate_native_mp4(&mp4);
    let native = RemuxSession::open(&mp4).expect("probe de MP4 nativo falhou");
    assert!(
        native.is_none(),
        "MP4 H.264/AAC nativo deve manter fluxo direto"
    );
}

struct Peer {
    rtc: Rtc,
    socket: UdpSocket,
    channel: Option<str0m::channel::ChannelId>,
    received: VecDeque<Vec<u8>>,
}

impl Peer {
    fn drain(&mut self) -> Instant {
        loop {
            match self.rtc.poll_output().unwrap() {
                Output::Timeout(at) => return at,
                Output::Transmit(transmit) => {
                    let _ = self
                        .socket
                        .try_send_to(&transmit.contents, transmit.destination);
                }
                Output::Event(Event::ChannelOpen(id, _)) => self.channel = Some(id),
                Output::Event(Event::ChannelData(data)) => self.received.push_back(data.data),
                Output::Event(_) => {}
            }
        }
    }

    async fn step(&mut self) {
        let deadline = self.drain();
        let mut buffer = vec![0; 2048];
        let wait = deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(50));
        let local = self.socket.local_addr().unwrap();
        tokio::select! {
            received = self.socket.recv_from(&mut buffer) => {
                let (n, source) = received.unwrap();
                if let Ok(receive) = Receive::new(Protocol::Udp, source, local, &buffer[..n]) {
                    self.rtc.handle_input(Input::Receive(Instant::now(), receive)).unwrap();
                }
            }
            _ = tokio::time::sleep(wait) => {
                self.rtc.handle_input(Input::Timeout(Instant::now())).unwrap();
            }
        }
        self.drain();
    }

    fn request(&mut self, request: Request) {
        let id = self.channel.unwrap();
        assert!(
            self.rtc
                .channel(id)
                .unwrap()
                .write(true, &request.encode())
                .unwrap()
        );
        self.drain();
    }

    async fn fetch(&mut self, item: Item, max: usize) -> Vec<u8> {
        let mut assembly = Assembly::new(item);
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            while let Some(message) = self.received.pop_front() {
                let fragment = datachannel::decode(&message).unwrap();
                if fragment.item != item {
                    continue;
                }
                assert!(fragment.ok, "anfitrião recusou {item:?}");
                if let Some(done) = assembly.push(&fragment, max).unwrap() {
                    return done;
                }
            }
            assert!(Instant::now() < deadline, "resposta não chegou: {item:?}");
            self.step().await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn webrtc_host_serves_mse_index_init_and_remuxed_segments() {
    if !has_ffmpeg_cli() || !ffmpeg::is_available() {
        return;
    }
    let mkv = cache_dir().join("webrtc-ac3.mkv");
    generate_mkv(&mkv);
    let (_, index) = ChunkIndex::compute_file(&mkv, CHUNK_SIZE).unwrap();
    let index = Arc::new(index);

    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let local = socket.local_addr().unwrap();
    let mut rtc = Rtc::builder().build(Instant::now());
    rtc.add_local_candidate(Candidate::host(local, "udp").unwrap());
    let mut peer = Peer {
        rtc,
        socket,
        channel: None,
        received: VecDeque::new(),
    };
    peer.drain();
    let mut change = peer.rtc.sdp_api();
    change.add_channel(datachannel::LABEL.into());
    let (offer, pending) = change.apply().unwrap();
    peer.drain();

    let (answer, host) = webrtc::prepare(&offer.to_sdp_string(), mkv, index, 12.0, false, true)
        .await
        .unwrap();
    let mse = host.mse_info().expect("MKV deve expor metadados MSE");
    assert_eq!(mse.audio_tracks.len(), 2);

    let (events, _rx) = mpsc::channel(64);
    let task = host.run(7, events);
    peer.rtc
        .sdp_api()
        .accept_answer(pending, SdpAnswer::from_sdp_string(&answer).unwrap())
        .unwrap();
    peer.drain();

    let deadline = Instant::now() + Duration::from_secs(20);
    while peer.channel.is_none() {
        assert!(Instant::now() < deadline, "canal de dados não abriu");
        peer.step().await;
    }

    peer.request(Request::MseIndex);
    let raw_index = peer.fetch(Item::MseIndex, 1 << 20).await;
    let segments = decode_mse_index(&raw_index).unwrap();
    assert_eq!(segments.len(), mse.segments as usize);

    peer.request(Request::MseInit(0));
    let init = peer.fetch(Item::MseInit(0), 1 << 20).await;
    assert!(contains_box(&init, b"ftyp"));

    let last = mse.segments - 1;
    peer.request(Request::MseSegment {
        track: 0,
        segment: last,
    });
    let seg = peer
        .fetch(
            Item::MseSegment {
                track: 0,
                segment: last,
            },
            16 << 20,
        )
        .await;
    assert!(contains_box(&seg, b"moof"));
    assert!(contains_box(&seg, b"mdat"));

    peer.request(Request::MseInit(1));
    let init1 = peer.fetch(Item::MseInit(1), 1 << 20).await;
    assert!(contains_box(&init1, b"moov"));

    task.abort();
}

fn generate_mkv_with_subtitles(path: &Path, dir: &Path) {
    let srt = dir.join("embedded-pt.srt");
    let ass = dir.join("embedded-en.ass");
    fs::write(
        &srt,
        "1\r\n00:00:01,000 --> 00:00:04,000\r\n<i>Primeira fala SRT</i>\r\n\r\n2\r\n00:00:06,000 --> 00:00:09,500\r\nSegunda fala SRT\r\n",
    )
    .unwrap();
    fs::write(
        &ass,
        "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:04.00,Default,,0,0,0,,{\\an8\\i1}First ASS\\NSecond line\nDialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,{\\p1}m 0 0 l 100 0 100 100\nDialogue: 0,0:00:06.50,0:00:09.50,Default,,0,0,0,,{\\b1}Third ASS cue\n",
    )
    .unwrap();
    let status = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=24",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-i",
        ])
        .arg(&srt)
        .arg("-i")
        .arg(&ass)
        .args([
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-map",
            "2:s:0",
            "-map",
            "3:s:0",
            "-t",
            "10",
            "-c:v",
            "libx264",
            "-profile:v",
            "baseline",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "48",
            "-c:a",
            "ac3",
            "-b:a",
            "192k",
            "-c:s:0",
            "subrip",
            "-metadata:s:s:0",
            "language=por",
            "-metadata:s:s:0",
            "title=Portugues SRT",
            "-disposition:s:0",
            "default",
            "-c:s:1",
            "ass",
            "-metadata:s:s:1",
            "language=eng",
            "-metadata:s:s:1",
            "title=English ASS",
            "-disposition:s:1",
            "0",
        ])
        .arg(path)
        .status()
        .expect("falha ao executar ffmpeg");
    assert!(
        status.success(),
        "ffmpeg falhou ao gerar MKV com legendas embutidas"
    );
}

#[test]
fn bitmap_subtitle_codecs_are_skipped_and_text_codecs_accepted() {
    for bitmap in ["hdmv_pgs_subtitle", "dvd_subtitle", "dvb_subtitle", "xsub"] {
        assert_eq!(TextSubtitleCodec::from_codec_name(bitmap), None);
    }
    for text in ["subrip", "srt", "ass", "ssa", "webvtt", "text", "mov_text"] {
        assert!(TextSubtitleCodec::from_codec_name(text).is_some());
    }
}

#[test]
fn mkv_extracts_embedded_srt_and_ass_subtitles_to_webvtt() {
    if !has_ffmpeg_cli() || !ffmpeg::is_available() {
        return;
    }
    let dir = cache_dir();
    let mkv = dir.join("sample-subtitles.mkv");
    generate_mkv_with_subtitles(&mkv, &dir);

    let (remux, subtitles) = RemuxSession::open_for_web(&mkv);
    assert!(remux.is_some());
    let tracks = subtitles.tracks();
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[0].index, 0);
    assert_eq!(tracks[0].language.as_deref(), Some("por"));
    assert_eq!(tracks[0].title.as_deref(), Some("Portugues SRT"));
    assert_eq!(tracks[0].codec, "subrip");
    assert!(tracks[0].default);

    assert_eq!(tracks[1].index, 1);
    assert_eq!(tracks[1].language.as_deref(), Some("eng"));
    assert_eq!(tracks[1].title.as_deref(), Some("English ASS"));
    assert_eq!(tracks[1].codec, "ass");
    assert!(!tracks[1].default);

    let (name0, vtt0) = subtitles.extract(0).unwrap();
    assert!(name0.contains("Portugues SRT"));
    assert!(vtt0.starts_with("WEBVTT\n\n"));
    assert!(vtt0.contains("<i>Primeira fala SRT</i>"));
    assert!(vtt0.contains("Segunda fala SRT"));

    let (name1, vtt1) = subtitles.extract(1).unwrap();
    assert!(name1.contains("English ASS"));
    assert!(vtt1.starts_with("WEBVTT\n\n"));
    assert!(vtt1.contains("First ASS\nSecond line"));
    assert!(vtt1.contains("Third ASS cue"));
    assert!(!vtt1.contains("{\\"));
    assert!(!vtt1.contains("m 0 0 l 100"));

    assert!(subtitles.extract(9).is_err());
}

fn generate_beeping_mkv(path: &Path, audio_codec: &str) {
    let status = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=24000/1001",
            "-f",
            "lavfi",
            "-i",
            "aevalsrc=sin(2*PI*1000*t)*lt(mod(t+0.5\\,1)\\,0.05):s=48000",
            "-t",
            "13",
            "-c:v",
            "libx264",
            "-profile:v",
            "high",
            "-bf",
            "3",
            "-g",
            "96",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            audio_codec,
        ])
        .arg(path)
        .status()
        .expect("falha ao executar ffmpeg");
    assert!(status.success(), "ffmpeg falhou ao gerar fixture com bipes");
}

struct SegmentAudio {
    start_ms: f64,
    end_ms: f64,
    beeps_ms: Vec<f64>,
}

fn segment_audio(path: &Path) -> SegmentAudio {
    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "a",
            "-show_entries",
            "packet=pts_time,duration_time",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .expect("falha ao executar ffprobe");
    let packets: Vec<(f64, f64)> = String::from_utf8_lossy(&probe.stdout)
        .lines()
        .filter_map(|line| {
            let (pts, duration) = line.split_once(',')?;
            Some((pts.parse().ok()?, duration.parse().ok()?))
        })
        .collect();
    let start_ms = packets.iter().map(|p| p.0).fold(f64::MAX, f64::min) * 1000.0;
    let end_ms = packets.iter().map(|p| p.0 + p.1).fold(0.0, f64::max) * 1000.0;

    let pcm = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args([
            "-map", "0:a", "-f", "s16le", "-ac", "1", "-ar", "48000", "-",
        ])
        .output()
        .expect("falha ao decodificar áudio")
        .stdout;
    let samples: Vec<i16> = pcm
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect();
    let mut beeps_ms = Vec::new();
    let mut loud = false;
    for (block, chunk) in samples.chunks(24).enumerate() {
        let peak = chunk.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        if peak > 8000 && !loud {
            beeps_ms.push(start_ms + (block * 24) as f64 / 48.0);
            loud = true;
        } else if peak < 2000 {
            loud = false;
        }
    }
    SegmentAudio {
        start_ms,
        end_ms,
        beeps_ms,
    }
}

#[test]
fn remuxed_audio_covers_every_segment_boundary_in_sync_with_the_source() {
    if !has_ffmpeg_cli() || !ffmpeg::is_available() {
        return;
    }
    let dir = cache_dir();
    for codec in ["ac3", "aac"] {
        let mkv = dir.join(format!("beeps-{codec}.mkv"));
        generate_beeping_mkv(&mkv, codec);
        let session = RemuxSession::open(&mkv)
            .expect("RemuxSession::open falhou")
            .expect("MKV deve exigir remux");
        let init = session.init_segment(0).unwrap();
        let specs = session.probe().segments.clone();
        assert!(specs.len() >= 3, "{codec}: poucos segmentos");

        let audio: Vec<SegmentAudio> = (0..specs.len() as u32)
            .map(|index| {
                let path = dir.join(format!("beeps-{codec}-{index}.mp4"));
                let mut bytes = init.clone();
                bytes.extend(session.media_segment(0, index).unwrap());
                fs::write(&path, bytes).unwrap();
                segment_audio(&path)
            })
            .collect();

        for (index, (spec, seg)) in specs.iter().zip(&audio).enumerate() {
            assert!(
                seg.start_ms <= spec.start_ms as f64 + 1.0,
                "{codec}: o áudio do segmento {index} começa em {} ms, depois do vídeo ({} ms)",
                seg.start_ms,
                spec.start_ms
            );
            if let Some(next) = audio.get(index + 1) {
                assert!(
                    seg.end_ms >= next.start_ms,
                    "{codec}: buraco de áudio entre os segmentos {index} e {} ({} ms até {} ms)",
                    index + 1,
                    seg.end_ms,
                    next.start_ms
                );
            }
            if index == 0 {
                continue;
            }
            assert!(
                !seg.beeps_ms.is_empty(),
                "{codec}: segmento {index} sem bipes"
            );
            for beep in &seg.beeps_ms {
                let offset = beep - 500.0 - ((beep - 500.0) / 1000.0).round() * 1000.0;
                assert!(
                    offset.abs() <= 3.0,
                    "{codec}: bipe do segmento {index} em {beep} ms, fora do lugar por {offset} ms"
                );
            }
        }
    }
}

fn generate_b_frame_mkv(path: &Path) {
    let status = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=24",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-t",
            "12",
            "-c:v",
            "libx264",
            "-profile:v",
            "high",
            "-bf",
            "2",
            "-g",
            "48",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "ac3",
            "-b:a",
            "192k",
        ])
        .arg(path)
        .status()
        .expect("falha ao executar ffmpeg");
    assert!(
        status.success(),
        "ffmpeg falhou ao gerar fixture com B-frames"
    );
}

fn ffprobe_frame_pts_ms(path: &Path) -> Vec<f64> {
    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v",
            "-show_entries",
            "frame=pts_time",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .expect("falha ao executar ffprobe");
    String::from_utf8_lossy(&probe.stdout)
        .lines()
        .filter_map(|line| {
            let value = line.split(',').next()?.trim();
            value.parse::<f64>().ok()
        })
        .map(|secs| secs * 1000.0)
        .collect()
}

#[test]
fn b_frame_video_keeps_presentation_timestamps_monotonic_across_segments() {
    if !has_ffmpeg_cli() || !ffmpeg::is_available() {
        return;
    }
    let dir = cache_dir();
    let mkv = dir.join("bframes.mkv");
    generate_b_frame_mkv(&mkv);

    let session = RemuxSession::open(&mkv)
        .expect("RemuxSession::open falhou")
        .expect("MKV com B-frames deve exigir remux");
    let init = session.init_segment(0).unwrap();
    let specs = session.probe().segments.clone();
    assert!(specs.len() >= 3, "poucos segmentos para conferir B-frames");

    let frame_step_ms = 1000.0 / 24.0;
    let mut source = ffprobe_frame_pts_ms(&mkv);
    assert!(source.len() > 200, "fixture com poucos quadros");
    source.sort_by(|a, b| a.partial_cmp(b).unwrap());

    for index in 0..3u32 {
        let spec = &specs[index as usize];
        let path = dir.join(format!("bframes-{index}.mp4"));
        let mut bytes = init.clone();
        bytes.extend(session.media_segment(0, index).unwrap());
        fs::write(&path, bytes).unwrap();

        let mut frames = ffprobe_frame_pts_ms(&path);
        assert!(frames.len() >= 40, "segmento {index} tem poucos quadros");
        frames.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let first = frames[0];
        assert!(
            (first - spec.start_ms as f64).abs() <= 50.0,
            "segmento {index}: primeiro quadro em {first} ms, esperado {} ms",
            spec.start_ms
        );
        for pair in frames.windows(2) {
            let step = pair[1] - pair[0];
            assert!(
                (step - frame_step_ms).abs() <= 8.0,
                "segmento {index}: intervalo de {step} ms entre quadros (esperado {frame_step_ms} ms)"
            );
        }
        for ts in &frames {
            let closest = source
                .iter()
                .fold(f64::MAX, |best, other| best.min((other - ts).abs()));
            assert!(
                closest <= 12.0,
                "segmento {index}: quadro em {ts} ms ficou {closest} ms fora do original"
            );
        }
    }
}

#[test]
fn cancelled_segment_fails_immediately_without_filling_the_cache() {
    if !has_ffmpeg_cli() || !ffmpeg::is_available() {
        return;
    }
    let mkv = cache_dir().join("cancel-ac3.mkv");
    generate_mkv(&mkv);
    let session = RemuxSession::open(&mkv)
        .expect("RemuxSession::open falhou")
        .expect("MKV com AC-3 deve ativar remux MSE");

    let cancel = AtomicBool::new(true);
    let err = session
        .media_segment_cancellable(0, 0, &cancel)
        .expect_err("segmento cancelado deve falhar");
    assert!(err.contains("cancelado"), "erro inesperado: {err}");
    assert!(session.media_segment(0, 0).is_ok());

    cancel.store(false, Ordering::Relaxed);
    let first = session.media_segment_cancellable(0, 1, &cancel).unwrap();
    let again = session.media_segment_cancellable(0, 1, &cancel).unwrap();
    assert_eq!(first, again, "cache LRU deve devolver o mesmo segmento");
}

#[test]
fn ten_bit_h264_is_never_announced_to_the_browser() {
    if !has_ffmpeg_cli() || !ffmpeg::is_available() {
        return;
    }
    let mkv = cache_dir().join("high10.mkv");
    let status = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=24",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-t",
            "4",
            "-c:v",
            "libx264",
            "-profile:v",
            "high10",
            "-pix_fmt",
            "yuv420p10le",
            "-g",
            "24",
            "-c:a",
            "aac",
            "-b:a",
            "96k",
        ])
        .arg(&mkv)
        .status()
        .expect("falha ao executar ffmpeg");
    if !status.success() {
        return;
    }
    let (remux, subtitles) = RemuxSession::open_for_web(&mkv);
    assert!(
        remux.is_none(),
        "H.264 High 10 não pode ser anunciado ao MSE"
    );
    assert!(subtitles.tracks().is_empty());
}

fn run_ffmpeg(args: &[&str], output: &Path) {
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .arg(output)
        .status()
        .expect("falha ao executar ffmpeg");
    assert!(status.success(), "ffmpeg falhou com {args:?}");
}

fn ffprobe_keyframes(path: &Path) -> Vec<f64> {
    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "packet=pts_time,flags",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .expect("falha ao executar ffprobe");
    let mut keys: Vec<f64> = String::from_utf8_lossy(&probe.stdout)
        .lines()
        .filter_map(|line| {
            let (pts, flags) = line.split_once(',')?;
            let pts = pts.parse::<f64>().ok()?;
            (flags.contains('K') && pts >= 0.0).then_some(pts)
        })
        .collect();
    keys.sort_by(f64::total_cmp);
    keys
}

struct CountingReader {
    file: File,
    read: u64,
}

impl Read for CountingReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.file.read(buffer)?;
        self.read += count as u64;
        Ok(count)
    }
}

impl Seek for CountingReader {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.file.seek(position)
    }
}

#[test]
fn mp4_keyframes_come_from_the_index_and_match_ffprobe() {
    if !has_ffmpeg_cli() {
        return;
    }
    let dir = cache_dir();
    let video = "testsrc2=size=320x180:rate=24000/1001:duration=20";
    let audio = "sine=frequency=440:sample_rate=48000:duration=20";
    let encode = [
        "-c:v", "libx264", "-pix_fmt", "yuv420p", "-g", "48", "-c:a", "ac3",
    ];
    let with_b_frames = dir.join("indice-b-frames.mp4");
    let mut args = vec!["-f", "lavfi", "-i", video, "-f", "lavfi", "-i", audio];
    args.extend(encode);
    args.extend(["-bf", "3"]);
    run_ffmpeg(&args, &with_b_frames);
    let source = with_b_frames.to_str().unwrap();

    let variants: [(&str, Vec<&str>); 5] = [
        (
            "indice-no-inicio.mp4",
            vec!["-i", source, "-c", "copy", "-movflags", "+faststart"],
        ),
        (
            "indice-ctts-negativo.mp4",
            vec![
                "-i",
                source,
                "-c",
                "copy",
                "-movflags",
                "+negative_cts_offsets",
            ],
        ),
        (
            "indice-video-atrasado.mp4",
            vec![
                "-itsoffset",
                "1.5",
                "-i",
                source,
                "-i",
                source,
                "-map",
                "0:v",
                "-map",
                "1:a",
                "-c",
                "copy",
            ],
        ),
        (
            "indice-cortado.mp4",
            vec!["-ss", "5.3", "-i", source, "-t", "9.1", "-c", "copy"],
        ),
        ("indice.mov", vec!["-i", source, "-c", "copy"]),
    ];
    let mut files = vec![with_b_frames.clone()];
    for (name, args) in &variants {
        let path = dir.join(name);
        run_ffmpeg(args, &path);
        files.push(path);
    }
    for path in &files {
        let mut reader = CountingReader {
            file: File::open(path).unwrap(),
            read: 0,
        };
        let indexed = scan_mp4_keyframes(&mut reader)
            .unwrap_or_else(|| panic!("{} sem índice", path.display()));
        let expected = ffprobe_keyframes(path);
        assert!(expected.len() > 2);
        assert_eq!(indexed.len(), expected.len(), "{}", path.display());
        for (ours, theirs) in indexed.iter().zip(&expected) {
            assert!(
                (ours - theirs).abs() < 0.001,
                "{}: {ours} em vez de {theirs}",
                path.display()
            );
        }
        let size = fs::metadata(path).unwrap().len();
        assert!(
            reader.read * 10 < size,
            "{} de {size} bytes lidos",
            reader.read
        );
    }

    let fragmented = dir.join("indice-fragmentado.mp4");
    run_ffmpeg(
        &[
            "-i",
            source,
            "-c",
            "copy",
            "-movflags",
            "+frag_keyframe+delay_moov",
        ],
        &fragmented,
    );
    let indexed = scan_mp4_keyframes(&mut File::open(&fragmented).unwrap());
    assert_eq!(indexed, None);
    files.push(fragmented);

    for path in &files {
        let session = RemuxSession::open(path).unwrap().unwrap();
        let segments = &session.probe().segments;
        assert!(segments.len() > 1, "{}", path.display());
        for index in 0..segments.len() as u32 {
            let segment = session.media_segment(0, index).unwrap();
            assert!(contains_box(&segment, b"mdat"), "{}", path.display());
        }
        fs::remove_file(path).unwrap();
    }
}
