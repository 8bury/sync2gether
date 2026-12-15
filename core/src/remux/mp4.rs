use shiguredo_mp4::{
    BoxHeader, BoxType, Decode,
    boxes::{
        CttsBox, EdtsBox, ElstBox, ElstEntry, HdlrBox, MdhdBox, MdiaBox, MinfBox, MoovBox, MvexBox,
        MvhdBox, StblBox, StssBox, SttsBox, TrakBox,
    },
};
use std::io::{Read, Seek, SeekFrom};

const MAX_MOOV_BYTES: u64 = 128 * 1024 * 1024;
const MAX_SAMPLES: u64 = 20_000_000;

pub fn scan_mp4_keyframes<R: Read + Seek>(reader: &mut R) -> Option<Vec<f64>> {
    let moov = read_moov(reader)?;
    let (_, moov) = BoxHeader::decode_header_and_payload(&moov).ok()?;
    if child(moov, MvexBox::TYPE).is_some() {
        return None;
    }
    let movie_timescale = leaf::<MvhdBox>(moov, MvhdBox::TYPE)?.timescale.get();
    let (trak, mdia) = children(moov)
        .filter(|found| found.kind == TrakBox::TYPE)
        .find_map(|trak| {
            let mdia = child(trak.payload, MdiaBox::TYPE)?.payload;
            let handler = leaf::<HdlrBox>(mdia, HdlrBox::TYPE)?.handler_type;
            (handler == HdlrBox::HANDLER_TYPE_VIDE).then_some((trak.payload, mdia))
        })?;
    let media_timescale = leaf::<MdhdBox>(mdia, MdhdBox::TYPE)?.timescale.get();
    let minf = child(mdia, MinfBox::TYPE)?.payload;
    let stbl = child(minf, StblBox::TYPE)?.payload;
    let edit = match child(trak, EdtsBox::TYPE) {
        Some(edts) => {
            let entries = leaf::<ElstBox>(edts.payload, ElstBox::TYPE)?.entries;
            Some(Edit::from_entries(
                &entries,
                movie_timescale,
                media_timescale,
            )?)
        }
        None => None,
    };

    let stts = leaf::<SttsBox>(stbl, SttsBox::TYPE)?;
    let ctts = match child(stbl, CttsBox::TYPE) {
        Some(_) => Some(leaf::<CttsBox>(stbl, CttsBox::TYPE)?),
        None => None,
    };
    let samples = presentation_ticks(&stts, ctts.as_ref())?;
    let mut keys: Vec<i64> = match child(stbl, StssBox::TYPE) {
        Some(_) => leaf::<StssBox>(stbl, StssBox::TYPE)?
            .sample_numbers
            .iter()
            .map(|number| samples.get(number.get() as usize - 1).copied())
            .collect::<Option<_>>()?,
        None => samples.clone(),
    };

    let (delay_secs, origin) = match &edit {
        Some(edit) => {
            keys.retain(|&tick| edit.contains(tick));
            (edit.delay_secs, edit.first_shown(&samples)?)
        }
        None => (0.0, 0),
    };
    keys.sort_unstable();
    keys.dedup();
    (!keys.is_empty()).then(|| {
        keys.into_iter()
            .map(|tick| delay_secs + (tick - origin) as f64 / f64::from(media_timescale))
            .collect()
    })
}

fn read_moov<R: Read + Seek>(reader: &mut R) -> Option<Vec<u8>> {
    let end = reader.seek(SeekFrom::End(0)).ok()?;
    let mut position = 0u64;
    while position < end {
        reader.seek(SeekFrom::Start(position)).ok()?;
        let mut head = [0u8; 8];
        reader.read_exact(&mut head).ok()?;
        let (size, kind) = head.split_at(4);
        let size = match u32::from_be_bytes(size.try_into().ok()?) {
            0 => end - position,
            1 => {
                let mut large = [0u8; 8];
                reader.read_exact(&mut large).ok()?;
                u64::from_be_bytes(large)
            }
            size => u64::from(size),
        };
        let next = position.checked_add(size)?;
        if size < 8 || next > end {
            return None;
        }
        if kind == MoovBox::TYPE.as_bytes() {
            if size > MAX_MOOV_BYTES {
                return None;
            }
            reader.seek(SeekFrom::Start(position)).ok()?;
            let mut moov = vec![0; size as usize];
            reader.read_exact(&mut moov).ok()?;
            return Some(moov);
        }
        position = next;
    }
    None
}

struct Child<'a> {
    kind: BoxType,
    bytes: &'a [u8],
    payload: &'a [u8],
}

fn children(payload: &[u8]) -> impl Iterator<Item = Child<'_>> {
    let mut rest = payload;
    std::iter::from_fn(move || {
        let (_, header_size) = BoxHeader::decode(rest).ok()?;
        let (header, payload) = BoxHeader::decode_header_and_payload(rest).ok()?;
        let (bytes, after) = rest.split_at_checked(header_size + payload.len())?;
        rest = after;
        Some(Child {
            kind: header.box_type,
            bytes,
            payload,
        })
    })
}

fn child(payload: &[u8], kind: BoxType) -> Option<Child<'_>> {
    children(payload).find(|found| found.kind == kind)
}

fn leaf<B: Decode>(payload: &[u8], kind: BoxType) -> Option<B> {
    B::decode(child(payload, kind)?.bytes)
        .ok()
        .map(|(decoded, _)| decoded)
}

struct Edit {
    delay_secs: f64,
    media_start: i64,
    media_end: Option<i64>,
}

impl Edit {
    fn from_entries(entries: &[ElstEntry], movie: u32, media: u32) -> Option<Self> {
        let leading = entries.iter().take_while(|e| e.media_time == -1).count();
        let (empty, played) = entries.split_at(leading);
        let delay: u64 = empty.iter().map(|e| e.edit_duration).sum();
        let delay_secs = delay as f64 / f64::from(movie);
        match played {
            [only]
                if only.media_time >= 0
                    && only.media_rate.integer == 1
                    && only.media_rate.fraction == 0 =>
            {
                let length = i128::from(only.edit_duration) * i128::from(media) / i128::from(movie);
                let end = i64::try_from(i128::from(only.media_time) + length).ok()?;
                Some(Self {
                    delay_secs,
                    media_start: only.media_time,
                    media_end: (only.edit_duration > 0).then_some(end),
                })
            }
            _ => None,
        }
    }

    fn contains(&self, tick: i64) -> bool {
        tick >= self.media_start && self.media_end.is_none_or(|end| tick < end)
    }

    fn first_shown(&self, samples: &[i64]) -> Option<i64> {
        samples
            .iter()
            .copied()
            .filter(|&tick| self.contains(tick))
            .min()
    }
}

fn presentation_ticks(stts: &SttsBox, ctts: Option<&CttsBox>) -> Option<Vec<i64>> {
    let total: u64 = stts.entries.iter().map(|e| u64::from(e.sample_count)).sum();
    if total > MAX_SAMPLES {
        return None;
    }
    let mut offsets = ctts
        .map_or(&[][..], |ctts| &ctts.entries)
        .iter()
        .flat_map(|e| std::iter::repeat_n(e.sample_offset as i32, e.sample_count as usize));
    let mut ticks = Vec::with_capacity(total as usize);
    let mut decoded = 0i64;
    for entry in &stts.entries {
        for _ in 0..entry.sample_count {
            ticks.push(decoded + i64::from(offsets.next().unwrap_or(0)));
            decoded += i64::from(entry.sample_delta);
        }
    }
    Some(ticks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use shiguredo_mp4::{
        FixedPointNumber,
        boxes::{CttsEntry, SttsEntry},
    };
    use std::io::Cursor;

    fn edit(duration: u64, media_time: i64) -> ElstEntry {
        ElstEntry {
            edit_duration: duration,
            media_time,
            media_rate: FixedPointNumber::new(1, 0),
        }
    }

    #[test]
    fn sample_times_follow_variable_durations_and_signed_offsets() {
        let stts = SttsBox {
            entries: [(3, 100), (2, 50), (10, 100)]
                .map(|(sample_count, sample_delta)| SttsEntry {
                    sample_count,
                    sample_delta,
                })
                .to_vec(),
        };
        let ctts = CttsBox {
            version: 0,
            entries: [(4, 200), (1, i64::from(-50i32 as u32)), (10, 0)]
                .map(|(sample_count, sample_offset)| CttsEntry {
                    sample_count,
                    sample_offset,
                })
                .to_vec(),
        };
        assert_eq!(
            presentation_ticks(&stts, Some(&ctts)).unwrap()[..8],
            [200, 300, 400, 500, 300, 400, 500, 600]
        );
        assert_eq!(
            presentation_ticks(&stts, None).unwrap()[..6],
            [0, 100, 200, 300, 350, 400]
        );
        let hostile = SttsBox {
            entries: vec![SttsEntry {
                sample_count: u32::MAX,
                sample_delta: 1,
            }],
        };
        assert_eq!(presentation_ticks(&hostile, None), None);
    }

    #[test]
    fn only_a_single_played_edit_is_understood() {
        let delayed = Edit::from_entries(&[edit(500, -1), edit(2_000, 1_024)], 1_000, 12_800);
        let delayed = delayed.unwrap();
        assert_eq!(delayed.delay_secs, 0.5);
        assert!(!delayed.contains(1_023));
        assert!(delayed.contains(1_024));
        assert!(delayed.contains(26_623));
        assert!(!delayed.contains(26_624));
        assert_eq!(
            delayed.first_shown(&[0, 1_000, 2_000, 1_500, 30_000]),
            Some(1_500)
        );
        assert!(Edit::from_entries(&[edit(500, -1)], 1_000, 12_800).is_none());
        assert!(Edit::from_entries(&[edit(1, 0), edit(1, 50)], 1_000, 12_800).is_none());
        let mut slowed = edit(1_000, 0);
        slowed.media_rate = FixedPointNumber::new(2, 0);
        assert!(Edit::from_entries(&[slowed], 1_000, 12_800).is_none());
    }

    #[test]
    fn damaged_files_are_refused_without_panicking() {
        let mut oversized = 100u32.to_be_bytes().to_vec();
        oversized.extend(b"moov");
        let mut empty = 8u32.to_be_bytes().to_vec();
        empty.extend(b"moov");
        let mut looping = 4u32.to_be_bytes().to_vec();
        looping.extend(b"free");
        for bytes in [Vec::new(), b"abc".to_vec(), oversized, empty, looping] {
            assert_eq!(scan_mp4_keyframes(&mut Cursor::new(bytes)), None);
        }
    }
}
