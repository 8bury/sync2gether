use std::io::{BufRead, Write};
use sync2gether_core::{chunks, code::Code, datachannel, device_name, protocol::*, relay_wire, subtitle, theme};

fn json<T: serde::Serialize + serde::de::DeserializeOwned>(bytes: &[u8], valid: impl Fn(&T) -> bool) -> String {
    match serde_json::from_slice::<T>(bytes) {
        Ok(value) => format!("{} {}", valid(&value), serde_json::to_string(&value).unwrap()),
        Err(_) => "refused".into(),
    }
}

fn valid(message: &Message) -> bool {
    match message {
        Message::Presence(v) => v.valid(),
        Message::Request(v) => v.valid(),
        Message::State(v) => v.valid(),
        Message::StreamOffer(v) => v.valid(),
        Message::WebStreamOffer(v) => v.valid(),
        Message::WebStreamAnswer(v) => v.valid(),
        Message::SubtitleChunk(v) => v.valid(),
        _ => true,
    }
}

fn run(kind: &str, bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    match kind {
        "message" => json(bytes, valid),
        "request" => json::<relay_wire::Request>(bytes, |_| true),
        "reply" => json::<relay_wire::Reply>(bytes, |_| true),
        "code" => Code::parse(&text).map_or("refused".into(), |c| c.to_string()),
        "name" => format!("{} {}", valid_file_name(&text), device_name(&text)),
        "vtt" => subtitle::from_bytes(bytes).unwrap_or_else(|e| format!("{e:?}")),
        "srt" => subtitle::sanitize_srt_text(&text),
        "ass" => subtitle::sanitize_ass_packet(&text),
        "shift" => {
            let (delay, vtt) = text.split_once('|').unwrap();
            subtitle::shift_webvtt(vtt, delay.parse().unwrap())
        }
        "split" => match subtitle::split_chunks_for_track(7, "Legenda.srt", &text, Some(2)) {
            Ok(parts) => parts.into_iter().map(|c| serde_json::to_string(&Message::SubtitleChunk(Box::new(c))).unwrap()).collect(),
            Err(e) => format!("{e:?}"),
        },
        "data" => datachannel::Request::decode(bytes).map_or("refused".into(), |r| format!("{:?}", r.encode())),
        "index" => datachannel::decode_mse_index(bytes).map_or("refused".into(), |s| format!("{:?}", datachannel::encode_mse_index(&s))),
        "media" => {
            let mut id = chunks::Identifier::new(4096);
            for part in bytes.chunks(777) { id.update(part); }
            let (media, table) = id.finish();
            format!("{} {} {}", media.hash, media.bytes, chunks::table_digest(&table))
        }
        "css" => theme::css_tokens(),
        _ => panic!("tipo desconhecido"),
    }
}

fn main() {
    let input = std::io::BufReader::new(std::fs::File::open(std::env::args().nth(1).unwrap()).unwrap());
    let mut out = std::io::BufWriter::new(std::io::stdout());
    for line in input.lines() {
        let line = line.unwrap();
        let (kind, hex) = line.split_once(' ').unwrap();
        let bytes: Vec<u8> = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()).collect();
        for byte in run(kind, &bytes).bytes() { write!(out, "{byte:02x}").unwrap(); }
        writeln!(out).unwrap();
    }
}
