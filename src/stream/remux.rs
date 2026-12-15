use super::ffmpeg::Ffmpeg;
use serde::Deserialize;
use std::{
    collections::{HashMap, VecDeque},
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
};
use sync2gether_core::{
    datachannel::{MseSegmentInfo, NO_AUDIO_TRACK, encode_mse_index},
    protocol::{
        AudioTrackInfo, MAX_AUDIO_TRACKS, MAX_MSE_SEGMENTS, MAX_SUBTITLE_TRACKS, SubtitleTrackInfo,
        WebStreamMse, valid_file_name,
    },
    remux::{init_from_mkv, mux_mkv_segment, scan_mkv_keyframes, scan_mp4_keyframes},
    subtitle::{
        SubtitleCue, SubtitleError, build_webvtt, decode_bytes, sanitize_ass_packet,
        sanitize_srt_text,
    },
};

const TARGET_SEGMENT_MS: u64 = 4_000;
const MAX_CACHED_SEGMENTS: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextSubtitleCodec {
    SubRip,
    Ass,
    WebVtt,
    Text,
    MovText,
}

impl TextSubtitleCodec {
    pub fn from_codec_name(name: &str) -> Option<Self> {
        match name {
            "subrip" | "srt" => Some(Self::SubRip),
            "ass" | "ssa" => Some(Self::Ass),
            "webvtt" => Some(Self::WebVtt),
            "text" => Some(Self::Text),
            "mov_text" => Some(Self::MovText),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AudioStreamMeta {
    pub info: AudioTrackInfo,
    pub stream_index: usize,
    pub copy_aac: bool,
}

#[derive(Clone, Debug)]
pub struct SubtitleStreamMeta {
    pub info: SubtitleTrackInfo,
    pub stream_index: usize,
    pub codec: TextSubtitleCodec,
}

#[derive(Clone, Debug)]
pub struct SegmentSpec {
    pub start_secs: f64,
    pub end_secs: Option<f64>,
    pub start_ms: u64,
    pub duration_ms: u32,
}

#[derive(Clone, Debug)]
pub struct MediaProbe {
    pub format_name: String,
    pub video_stream: usize,
    pub video_codec_name: String,
    pub video_codec_string: String,
    pub origin_secs: f64,
    pub duration_secs: f64,
    pub audio_streams: Vec<AudioStreamMeta>,
    pub default_audio: Option<u8>,
    pub subtitle_streams: Vec<SubtitleStreamMeta>,
    pub segments: Vec<SegmentSpec>,
    pub needs_remux: bool,
}

impl MediaProbe {
    pub fn mime(&self, track: Option<u8>) -> String {
        let has_audio = track.is_some_and(|idx| {
            self.audio_streams
                .iter()
                .any(|audio| audio.info.index == idx)
        });
        if has_audio {
            format!(
                "video/mp4; codecs=\"{}, mp4a.40.2\"",
                self.video_codec_string
            )
        } else {
            format!("video/mp4; codecs=\"{}\"", self.video_codec_string)
        }
    }

    pub fn web_stream_mse(&self) -> WebStreamMse {
        let audio_transcoded = self.default_audio.is_some_and(|idx| {
            self.audio_streams
                .iter()
                .find(|a| a.info.index == idx)
                .is_some_and(|a| !a.copy_aac)
        });
        WebStreamMse {
            mime: self.mime(self.default_audio),
            duration: self.duration_secs,
            segments: self.segments.len() as u32,
            audio_tracks: self.audio_streams.iter().map(|a| a.info.clone()).collect(),
            default_audio: self.default_audio,
            audio_transcoded,
        }
    }

    pub fn encoded_index(&self) -> Vec<u8> {
        let infos: Vec<MseSegmentInfo> = self
            .segments
            .iter()
            .map(|seg| MseSegmentInfo {
                start_ms: seg.start_ms,
                duration_ms: seg.duration_ms,
            })
            .collect();
        encode_mse_index(&infos)
    }
}

#[derive(Clone, Debug)]
pub struct EmbeddedSubtitles {
    path: PathBuf,
    origin_ms: i64,
    tracks: Vec<SubtitleStreamMeta>,
}

impl EmbeddedSubtitles {
    pub fn empty() -> Self {
        Self {
            path: PathBuf::new(),
            origin_ms: 0,
            tracks: Vec::new(),
        }
    }

    pub fn from_probe(path: PathBuf, probe: &MediaProbe, use_origin: bool) -> Self {
        Self {
            path,
            origin_ms: if use_origin {
                (probe.origin_secs * 1000.0).round() as i64
            } else {
                0
            },
            tracks: probe.subtitle_streams.clone(),
        }
    }

    pub fn tracks(&self) -> Vec<SubtitleTrackInfo> {
        self.tracks.iter().map(|t| t.info.clone()).collect()
    }

    pub fn extract(&self, track_index: u8) -> Result<(String, String), String> {
        let ff = resolve_ffmpeg()?;
        let Some(meta) = self.tracks.iter().find(|t| t.info.index == track_index) else {
            return Err("Faixa de legenda inexistente.".into());
        };
        let vtt = extract_subtitle_track(&ff, &self.path, meta, self.origin_ms)?;
        Ok((track_display_name(&meta.info), vtt))
    }
}

#[derive(Default)]
struct SegmentCache {
    inits: HashMap<u8, Vec<u8>>,
    segments: HashMap<(u8, u32), Vec<u8>>,
    order: VecDeque<(u8, u32)>,
}

impl SegmentCache {
    fn cached(&mut self, key: (u8, u32)) -> Option<Vec<u8>> {
        let bytes = self.segments.get(&key).cloned()?;
        self.touch(key);
        Some(bytes)
    }

    fn store(&mut self, key: (u8, u32), bytes: Vec<u8>) {
        self.segments.insert(key, bytes);
        self.touch(key);
        while self.segments.len() > MAX_CACHED_SEGMENTS {
            let Some(evicted) = self.order.pop_front() else {
                break;
            };
            self.segments.remove(&evicted);
        }
    }

    fn touch(&mut self, key: (u8, u32)) {
        if let Some(pos) = self.order.iter().position(|entry| *entry == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key);
    }
}

fn cache_lock(cache: &Mutex<SegmentCache>) -> MutexGuard<'_, SegmentCache> {
    cache.lock().unwrap_or_else(|err| err.into_inner())
}

fn resolve_ffmpeg() -> Result<Ffmpeg, String> {
    if let Some(dir) = std::env::var_os("SYNC2GETHER_FFMPEG_DIR").filter(|v| !v.is_empty()) {
        return Ffmpeg::load_from_dir(Some(Path::new(&dir)));
    }
    super::ffmpeg::global().cloned()
}

pub struct RemuxSession {
    ff: Ffmpeg,
    path: PathBuf,
    probe: MediaProbe,
    cache: Mutex<SegmentCache>,
}

fn push_args(out: &mut Vec<String>, items: &[&str]) {
    out.extend(items.iter().map(|&s| s.to_owned()));
}

impl RemuxSession {
    pub fn open(path: &Path) -> Result<Option<Self>, String> {
        let ff = resolve_ffmpeg()?;
        Self::open_with_owned(ff, path)
    }

    pub fn open_with_owned(ff: Ffmpeg, path: &Path) -> Result<Option<Self>, String> {
        let probe = probe_file_with(&ff, path)?;
        if !probe.needs_remux || probe.segments.is_empty() {
            return Ok(None);
        }
        Ok(Some(Self {
            ff,
            path: path.to_path_buf(),
            probe,
            cache: Mutex::new(SegmentCache::default()),
        }))
    }

    pub fn open_for_web(path: &Path) -> (Option<Self>, EmbeddedSubtitles) {
        let Ok(ff) = resolve_ffmpeg() else {
            return (None, EmbeddedSubtitles::empty());
        };
        let Ok(probe) = probe_file_with(&ff, path) else {
            return (None, EmbeddedSubtitles::empty());
        };
        let remux = if probe.needs_remux && !probe.segments.is_empty() {
            Some(Self {
                ff,
                path: path.to_path_buf(),
                probe: probe.clone(),
                cache: Mutex::new(SegmentCache::default()),
            })
        } else {
            None
        };
        let subtitles = EmbeddedSubtitles::from_probe(path.to_path_buf(), &probe, remux.is_some());
        (remux, subtitles)
    }

    pub fn probe(&self) -> &MediaProbe {
        &self.probe
    }

    fn resolve_audio(&self, track: u8) -> Result<Option<&AudioStreamMeta>, String> {
        if track == NO_AUDIO_TRACK {
            return Ok(None);
        }
        self.probe
            .audio_streams
            .iter()
            .find(|a| a.info.index == track)
            .map(Some)
            .ok_or_else(|| "Faixa de áudio inexistente.".into())
    }

    pub fn init_segment(&self, track: u8) -> Result<Vec<u8>, String> {
        if let Some(cached) = cache_lock(&self.cache).inits.get(&track).cloned() {
            return Ok(cached);
        }
        let audio = self.resolve_audio(track)?;
        let path_str = path_arg(&self.path)?;
        let mut args = Vec::new();
        push_args(
            &mut args,
            &["-hide_banner", "-loglevel", "error", "-i", &path_str],
        );
        let v_map = format!("0:{}", self.probe.video_stream);
        push_args(&mut args, &["-map", &v_map]);
        if let Some(meta) = audio {
            let a_map = format!("0:{}", meta.stream_index);
            push_args(&mut args, &["-map", &a_map]);
        }
        push_args(&mut args, &["-c:v", "copy"]);
        if let Some(meta) = audio {
            if meta.copy_aac {
                push_args(&mut args, &["-c:a", "copy"]);
            } else {
                push_args(
                    &mut args,
                    &["-c:a", "aac", "-ac", "2", "-ar", "48000", "-b:a", "192k"],
                );
            }
        }
        push_args(
            &mut args,
            &["-t", "0.1", "-sn", "-dn", "-f", "matroska", "pipe:1"],
        );
        let mkv = self
            .ff
            .run_ffmpeg_cancellable(&args, &AtomicBool::new(false))?;
        let bytes = init_from_mkv(&mkv, audio.is_some())?;
        cache_lock(&self.cache).inits.insert(track, bytes.clone());
        Ok(bytes)
    }

    pub fn media_segment(&self, track: u8, index: u32) -> Result<Vec<u8>, String> {
        self.media_segment_cancellable(track, index, &AtomicBool::new(false))
    }

    pub fn media_segment_cancellable(
        &self,
        track: u8,
        index: u32,
        cancel: &AtomicBool,
    ) -> Result<Vec<u8>, String> {
        if cancel.load(Ordering::Relaxed) {
            return Err("Segmento cancelado.".into());
        }
        let key = (track, index);
        if let Some(cached) = cache_lock(&self.cache).cached(key) {
            return Ok(cached);
        }
        let spec = self
            .probe
            .segments
            .get(index as usize)
            .ok_or_else(|| "Segmento fora do intervalo.".to_owned())?;
        let audio = self.resolve_audio(track)?;
        let path_str = path_arg(&self.path)?;
        let v_seek = format!("{:.6}", (spec.start_secs - 0.15).max(0.0));
        let transcode = audio.is_some_and(|a| !a.copy_aac);
        let mut args = Vec::new();
        push_args(
            &mut args,
            &[
                "-hide_banner",
                "-loglevel",
                "error",
                "-copyts",
                "-ss",
                &v_seek,
                "-i",
                &path_str,
            ],
        );
        if transcode {
            let a_seek = format!("{:.6}", (spec.start_secs - 0.5).max(0.0));
            push_args(&mut args, &["-copyts", "-ss", &a_seek, "-i", &path_str]);
        }
        let v_map = format!("0:{}", self.probe.video_stream);
        push_args(&mut args, &["-map", &v_map]);
        if let Some(meta) = audio {
            let a_map = format!("{}:{}", usize::from(transcode), meta.stream_index);
            push_args(&mut args, &["-map", &a_map]);
        }
        push_args(&mut args, &["-c:v", "copy"]);
        if let Some(meta) = audio {
            if meta.copy_aac {
                push_args(&mut args, &["-c:a", "copy"]);
            } else {
                let trim = match spec.end_secs {
                    Some(end) => {
                        format!("atrim=start={:.6}:end={:.6}", spec.start_secs, end + 0.06)
                    }
                    None => format!("atrim=start={:.6}", spec.start_secs),
                };
                push_args(
                    &mut args,
                    &[
                        "-af", &trim, "-c:a", "aac", "-ac", "2", "-ar", "48000", "-b:a", "192k",
                    ],
                );
            }
        }
        if let Some(end) = spec.end_secs {
            let to = format!("{:.6}", end + 0.5);
            push_args(&mut args, &["-to", &to]);
        }
        push_args(&mut args, &["-sn", "-dn", "-f", "matroska", "pipe:1"]);

        let mkv = self.ff.run_ffmpeg_cancellable(&args, cancel)?;
        if cancel.load(Ordering::Relaxed) {
            return Err("Segmento cancelado.".into());
        }
        let bytes = mux_mkv_segment(
            &mkv,
            index + 1,
            self.probe.origin_secs,
            spec.start_secs,
            spec.end_secs,
            audio.is_some(),
            transcode,
        )?;
        cache_lock(&self.cache).store(key, bytes.clone());
        Ok(bytes)
    }
}

#[derive(Deserialize)]
struct FfprobeOutput {
    #[serde(default)]
    format: FfprobeFormat,
    #[serde(default)]
    streams: Vec<FfprobeStream>,
}

#[derive(Default, Deserialize)]
struct FfprobeFormat {
    #[serde(default)]
    format_name: String,
    duration: Option<String>,
}

#[derive(Deserialize)]
struct FfprobeStream {
    index: usize,
    #[serde(default)]
    codec_type: String,
    #[serde(default)]
    codec_name: String,
    profile: Option<String>,
    level: Option<i32>,
    pix_fmt: Option<String>,
    channels: Option<u32>,
    #[serde(default)]
    disposition: FfprobeDisposition,
    #[serde(default)]
    tags: HashMap<String, String>,
}

#[derive(Default, Deserialize)]
struct FfprobeDisposition {
    #[serde(default)]
    default: i32,
}

fn path_arg(path: &Path) -> Result<String, String> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| "Caminho do arquivo não é UTF-8 válido.".into())
}

fn truncate_utf8(text: &mut String, max_bytes: usize) {
    if text.len() <= max_bytes {
        return;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
}

fn stream_tag(tags: &HashMap<String, String>, key: &str, max_bytes: usize) -> Option<String> {
    let mut val = tags
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.clone())
        .filter(|s| !s.is_empty())?;
    truncate_utf8(&mut val, max_bytes);
    Some(val)
}

fn h264_codec_string(
    profile: Option<&str>,
    level: Option<i32>,
    pix_fmt: Option<&str>,
) -> Option<String> {
    if let Some(p) = profile {
        let lower = p.to_ascii_lowercase();
        if lower.contains("10") || lower.contains("4:2:2") || lower.contains("4:4:4") {
            return None;
        }
    }
    if let Some(fmt) = pix_fmt {
        let lower = fmt.to_ascii_lowercase();
        if lower.contains("10")
            || lower.contains("12")
            || lower.contains("422")
            || lower.contains("444")
        {
            return None;
        }
    }
    let (profile_idc, compat) = match profile.unwrap_or("High") {
        "Constrained Baseline" => (0x42u8, 0xe0u8),
        "Baseline" => (0x42, 0x00),
        "Main" => (0x4d, 0x40),
        "Extended" => (0x58, 0x00),
        _ => (0x64, 0x00),
    };
    let level_idc = level
        .filter(|&l| (10..=62).contains(&l))
        .map(|l| l as u8)
        .unwrap_or(0x1f);
    Some(format!("avc1.{profile_idc:02x}{compat:02x}{level_idc:02x}"))
}

fn video_codec_string(stream: &FfprobeStream) -> Option<String> {
    match stream.codec_name.as_str() {
        "h264" => h264_codec_string(
            stream.profile.as_deref(),
            stream.level,
            stream.pix_fmt.as_deref(),
        ),
        "hevc" => Some("hvc1.1.6.L93.B0".into()),
        "vp9" => Some("vp09.00.10.08".into()),
        "av1" => Some("av01.0.04M.08".into()),
        _ => None,
    }
}

fn copy_aac_safe(codec_name: &str, channels: u8, profile: Option<&str>) -> bool {
    codec_name == "aac"
        && (1..=2).contains(&channels)
        && profile.is_none_or(|p| p.eq_ignore_ascii_case("LC"))
}

fn should_remux(
    path: &Path,
    format_name: &str,
    video_codec: &str,
    audio_streams: &[AudioStreamMeta],
) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let is_mp4 = format_name.contains("mp4") || format_name.contains("mov");
    let is_webm = format_name.contains("webm") && ext == "webm";
    let native_container = is_mp4 || is_webm;
    if !native_container || audio_streams.len() > 1 {
        return true;
    }
    if is_mp4 {
        let video_ok = matches!(video_codec, "h264" | "vp9" | "av1");
        let audio_ok = audio_streams.iter().all(|a| {
            matches!(a.info.codec.as_str(), "aac" | "opus" | "mp3") && a.info.channels <= 2
        });
        return !(video_ok && audio_ok);
    }
    let video_ok = matches!(video_codec, "vp8" | "vp9" | "av1");
    let audio_ok = audio_streams
        .iter()
        .all(|a| matches!(a.info.codec.as_str(), "opus" | "vorbis"));
    !(video_ok && audio_ok)
}

fn collect_keyframes(ff: &Ffmpeg, path: &Path, format_name: &str) -> Vec<f64> {
    if let Ok(file) = File::open(path) {
        let mut reader = BufReader::new(file);
        let indexed = if format_name.contains("matroska") {
            scan_mkv_keyframes(&mut reader)
        } else if format_name.contains("mp4") {
            scan_mp4_keyframes(&mut reader)
        } else {
            None
        };
        if let Some(keys) = indexed {
            return keys;
        }
    }
    let Ok(path_str) = path_arg(path) else {
        return Vec::new();
    };
    let args: Vec<String> = [
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "packet=pts_time,dts_time,flags",
        "-of",
        "csv=p=0",
        &path_str,
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let Ok(stdout) = ff.run_probe(&args) else {
        return Vec::new();
    };
    let mut keys = Vec::new();
    for line in String::from_utf8_lossy(&stdout).lines() {
        let mut parts = line.split(',');
        let pts = parts.next().unwrap_or_default().trim();
        let dts = parts.next().unwrap_or_default().trim();
        let flags = parts.next().unwrap_or_default().trim();
        if !flags.contains('K') {
            continue;
        }
        let secs = pts.parse::<f64>().ok().or_else(|| dts.parse::<f64>().ok());
        if let Some(secs) = secs.filter(|s| s.is_finite() && *s >= 0.0) {
            keys.push(secs);
        }
    }
    keys.sort_by(|a, b| a.total_cmp(b));
    keys.dedup_by(|a, b| (*a - *b).abs() < 0.0005);
    keys
}

fn build_segments(keys: &[f64], origin_secs: f64, duration_secs: f64) -> Vec<SegmentSpec> {
    let total_ms = (duration_secs * 1000.0).round().max(1.0) as u64;
    if keys.is_empty() {
        return vec![SegmentSpec {
            start_secs: origin_secs,
            end_secs: None,
            start_ms: 0,
            duration_ms: total_ms.min(u64::from(u32::MAX)) as u32,
        }];
    }
    let mut chosen: Vec<(f64, u64)> = Vec::new();
    for &secs in keys {
        let ms = ((secs - origin_secs).max(0.0) * 1000.0).round() as u64;
        if chosen
            .last()
            .is_none_or(|&(_, prev_ms)| ms.saturating_sub(prev_ms) >= TARGET_SEGMENT_MS)
        {
            chosen.push((secs, ms));
            if chosen.len() >= MAX_MSE_SEGMENTS as usize {
                break;
            }
        }
    }
    let mut segments = Vec::with_capacity(chosen.len());
    for i in 0..chosen.len() {
        let (start_secs, start_ms) = chosen[i];
        let (end_secs, end_ms) = if let Some(&(next_secs, next_ms)) = chosen.get(i + 1) {
            (Some(next_secs), next_ms)
        } else {
            (None, total_ms.max(start_ms + 1))
        };
        let duration_ms = end_ms.saturating_sub(start_ms).max(1) as u32;
        segments.push(SegmentSpec {
            start_secs,
            end_secs,
            start_ms,
            duration_ms,
        });
    }
    segments
}

pub fn probe_file_with(ff: &Ffmpeg, path: &Path) -> Result<MediaProbe, String> {
    let path_str = path_arg(path)?;
    let args: Vec<String> = [
        "-v",
        "error",
        "-show_format",
        "-show_streams",
        "-of",
        "json",
        &path_str,
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let stdout = ff.run_probe(&args)?;
    let info: FfprobeOutput = serde_json::from_slice(&stdout)
        .map_err(|_| "Não foi possível ler os metadados do arquivo.".to_owned())?;

    let mut video: Option<(usize, String, String)> = None;
    let mut audio_streams = Vec::new();
    let mut subtitle_streams = Vec::new();

    for stream in &info.streams {
        match stream.codec_type.as_str() {
            "video" if video.is_none() => {
                if let Some(codec_str) = video_codec_string(stream) {
                    video = Some((stream.index, stream.codec_name.clone(), codec_str));
                }
            }
            "audio" if audio_streams.len() < MAX_AUDIO_TRACKS => {
                let channels = stream.channels.unwrap_or(0).min(255) as u8;
                let mut codec = stream.codec_name.clone();
                truncate_utf8(&mut codec, 32);
                let idx = audio_streams.len() as u8;
                audio_streams.push(AudioStreamMeta {
                    info: AudioTrackInfo {
                        index: idx,
                        language: stream_tag(&stream.tags, "language", 32),
                        title: stream_tag(&stream.tags, "title", 128),
                        codec,
                        channels,
                        default: stream.disposition.default != 0,
                    },
                    stream_index: stream.index,
                    copy_aac: copy_aac_safe(
                        &stream.codec_name,
                        channels,
                        stream.profile.as_deref(),
                    ),
                });
            }
            "subtitle" if subtitle_streams.len() < MAX_SUBTITLE_TRACKS => {
                let mut codec_name = stream.codec_name.clone();
                truncate_utf8(&mut codec_name, 32);
                if let Some(text_codec) = TextSubtitleCodec::from_codec_name(&codec_name) {
                    let idx = subtitle_streams.len() as u8;
                    subtitle_streams.push(SubtitleStreamMeta {
                        info: SubtitleTrackInfo {
                            index: idx,
                            language: stream_tag(&stream.tags, "language", 32),
                            title: stream_tag(&stream.tags, "title", 128),
                            codec: codec_name,
                            default: stream.disposition.default != 0,
                        },
                        stream_index: stream.index,
                        codec: text_codec,
                    });
                }
            }
            _ => {}
        }
    }

    let Some((video_stream, video_codec_name, video_codec_string)) = video else {
        return Err("Nenhuma faixa de vídeo compatível com MSE encontrada.".into());
    };
    let default_audio = audio_streams
        .iter()
        .find(|a| a.info.default)
        .or_else(|| audio_streams.first())
        .map(|a| a.info.index);
    let needs_remux = should_remux(
        path,
        &info.format.format_name,
        &video_codec_name,
        &audio_streams,
    );
    let mut duration_secs = info
        .format
        .duration
        .as_deref()
        .and_then(|d| d.parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d > 0.0)
        .unwrap_or(0.0);
    let keys = if needs_remux {
        collect_keyframes(ff, path, &info.format.format_name)
    } else {
        Vec::new()
    };
    let origin_secs = keys.first().copied().unwrap_or(0.0);
    if duration_secs <= 0.0
        && let Some(&last_key) = keys.last()
    {
        duration_secs = (last_key - origin_secs).max(0.0) + (TARGET_SEGMENT_MS as f64 / 1000.0);
    }
    let segments = if needs_remux {
        build_segments(&keys, origin_secs, duration_secs)
    } else {
        Vec::new()
    };

    Ok(MediaProbe {
        format_name: info.format.format_name,
        video_stream,
        video_codec_name,
        video_codec_string,
        origin_secs,
        duration_secs,
        audio_streams,
        default_audio,
        subtitle_streams,
        segments,
        needs_remux,
    })
}

fn track_display_name(info: &SubtitleTrackInfo) -> String {
    let raw = match (&info.title, &info.language) {
        (Some(title), Some(lang)) => format!("{title} ({lang})"),
        (Some(title), None) => title.clone(),
        (None, Some(lang)) => lang.clone(),
        (None, None) => format!("Faixa {}", info.index + 1),
    };
    let clean: String = raw
        .chars()
        .map(|c| {
            if c.is_control()
                || matches!(
                    c,
                    '/' | '\\' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
                )
            {
                ' '
            } else {
                c
            }
        })
        .collect();
    let trimmed = clean.trim().to_owned();
    if valid_file_name(&trimmed) {
        trimmed
    } else {
        format!("Faixa {}", info.index + 1)
    }
}

fn extract_subtitle_track(
    ff: &Ffmpeg,
    path: &Path,
    meta: &SubtitleStreamMeta,
    origin_ms: i64,
) -> Result<String, String> {
    let path_str = path_arg(path)?;
    let (format, copy) = match meta.codec {
        TextSubtitleCodec::Ass => ("ass", true),
        _ => ("srt", false),
    };
    let mut args = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-i".into(),
        path_str,
        "-map".into(),
        format!("0:{}", meta.stream_index),
    ];
    if copy {
        args.extend(["-c:s".into(), "copy".into()]);
    }
    args.extend(["-f".into(), format.into(), "pipe:1".into()]);
    let raw = ff.run_ffmpeg_cancellable(&args, &AtomicBool::new(false))?;
    let text = decode_bytes(&raw).map_err(|_| "Legenda embutida inválida.".to_owned())?;
    let cues = match meta.codec {
        TextSubtitleCodec::Ass => parse_ass_cues(&text, origin_ms),
        _ => parse_srt_cues(&text, origin_ms),
    };
    build_webvtt(&cues).map_err(|err| match err {
        SubtitleError::TooLarge => "A legenda embutida excede o limite de 1 MiB.".into(),
        SubtitleError::Empty | SubtitleError::InvalidFormat | SubtitleError::InvalidName => {
            "A faixa de legenda embutida não contém falas válidas.".into()
        }
    })
}

fn parse_ass_cues(text: &str, origin_ms: i64) -> Vec<SubtitleCue> {
    let mut cues = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        if !trimmed.starts_with("Dialogue:") {
            continue;
        }
        let Some((start, end)) = ass_dialogue_timing(trimmed) else {
            continue;
        };
        let cleaned = sanitize_ass_packet(trimmed);
        if cleaned.is_empty() {
            continue;
        }
        let start_ms = (start - origin_ms).max(0);
        let end_ms = (end - origin_ms).max(start_ms + 1);
        cues.push(SubtitleCue {
            start_ms,
            end_ms,
            text: cleaned,
        });
    }
    cues
}

fn parse_srt_cues(text: &str, origin_ms: i64) -> Vec<SubtitleCue> {
    let mut cues = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim();
        if let Some((start, end)) = parse_srt_timing(line) {
            i += 1;
            let mut body = Vec::new();
            while i < lines.len() && !lines[i].trim().is_empty() {
                body.push(lines[i]);
                i += 1;
            }
            let cleaned = sanitize_srt_text(&body.join("\n"));
            if !cleaned.is_empty() {
                let start_ms = (start - origin_ms).max(0);
                let end_ms = (end - origin_ms).max(start_ms + 1);
                cues.push(SubtitleCue {
                    start_ms,
                    end_ms,
                    text: cleaned,
                });
            }
        } else {
            i += 1;
        }
    }
    cues
}

fn parse_srt_timing(line: &str) -> Option<(i64, i64)> {
    let (left, right) = line.split_once("-->")?;
    let start = parse_clock_ms(left.trim())?;
    let end = parse_clock_ms(right.split_whitespace().next()?)?;
    (end > start).then_some((start, end))
}

fn ass_dialogue_timing(text: &str) -> Option<(i64, i64)> {
    let trimmed = text.trim_start();
    let body = trimmed.strip_prefix("Dialogue:").unwrap_or(trimmed);
    let mut fields = body.split(',');
    fields.next()?;
    let start = parse_clock_ms(fields.next()?)?;
    let end = parse_clock_ms(fields.next()?)?;
    (end > start).then_some((start, end))
}

fn parse_clock_ms(value: &str) -> Option<i64> {
    let mut parts = value.trim().splitn(3, ':');
    let hours: i64 = parts.next()?.trim().parse().ok()?;
    let minutes: i64 = parts.next()?.trim().parse().ok()?;
    let rest = parts.next()?.trim();
    let (secs, fraction) = rest.split_once('.').or_else(|| rest.split_once(','))?;
    let secs: i64 = secs.trim().parse().ok()?;
    let millis = match fraction.len() {
        0 => 0,
        1 => fraction.parse::<i64>().ok()? * 100,
        2 => fraction.parse::<i64>().ok()? * 10,
        _ => fraction.get(..3)?.parse::<i64>().ok()?,
    };
    Some(hours * 3_600_000 + minutes * 60_000 + secs * 1_000 + millis)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_h264_profiles_that_browsers_cannot_decode() {
        assert_eq!(
            h264_codec_string(Some("High"), Some(40), Some("yuv420p")).as_deref(),
            Some("avc1.640028")
        );
        assert_eq!(
            h264_codec_string(Some("Main"), Some(40), Some("yuv420p")).as_deref(),
            Some("avc1.4d4028")
        );
        for profile in ["High 10", "High 4:2:2", "High 4:4:4 Predictive"] {
            assert_eq!(
                h264_codec_string(Some(profile), Some(40), Some("yuv420p")),
                None
            );
        }
        assert_eq!(
            h264_codec_string(Some("High"), Some(40), Some("yuv420p10le")),
            None
        );
    }

    #[test]
    fn only_stereo_aac_lc_may_be_copied() {
        assert!(copy_aac_safe("aac", 1, Some("LC")));
        assert!(copy_aac_safe("aac", 2, Some("LC")));
        assert!(!copy_aac_safe("aac", 0, Some("LC")));
        assert!(!copy_aac_safe("aac", 6, Some("LC")));
        assert!(!copy_aac_safe("aac", 2, Some("HE-AAC")));
        assert!(!copy_aac_safe("ac3", 2, Some("LC")));
    }

    #[test]
    fn parses_ass_dialogue_timestamps_and_clock_values() {
        let line = "Dialogue: 0,0:00:01.06,0:00:04.50,Default,,0,0,0,,{\\an8}Pernambuco";
        assert_eq!(ass_dialogue_timing(line), Some((1_060, 4_500)));
        assert_eq!(parse_clock_ms("1:02:03.45"), Some(3_723_450));
        assert_eq!(parse_clock_ms("0:00:02.500"), Some(2_500));
        assert_eq!(parse_clock_ms("0:00:02,500"), Some(2_500));
        assert_eq!(parse_clock_ms("texto"), None);
    }
}
