use super::{Role, Worker, link_lost};
use crate::{
    player,
    protocol::{MAX_SUBTITLE_BYTES, Message, SubtitleChunk},
};
use std::{collections::VecDeque, path::PathBuf};
use sync2gether_core::subtitle::{SubtitleError, from_bytes, split_chunks, split_chunks_for_track};
use tokio::sync::mpsc;

const OUTBOX_RESERVE: usize = 16;

pub(super) struct SharedSubtitle {
    chunks: Vec<SubtitleChunk>,
}

pub(super) enum SubtitleLoad {
    External {
        id: u64,
        result: Result<Option<(PathBuf, String, Vec<SubtitleChunk>)>, String>,
    },
    Embedded {
        id: u64,
        track: u8,
        result: Result<Vec<SubtitleChunk>, String>,
    },
}

fn load_subtitle_file(
    path: PathBuf,
    id: u64,
) -> Result<(PathBuf, String, Vec<SubtitleChunk>), String> {
    let errors = &crate::i18n::text().errors;
    let metadata = std::fs::metadata(&path).map_err(|_| errors.subtitle_read_failed.to_owned())?;
    if !metadata.is_file() {
        return Err(errors.not_regular_file.to_owned());
    }
    if metadata.len() > MAX_SUBTITLE_BYTES as u64 {
        return Err(errors.subtitle_too_large.to_owned());
    }
    let bytes = std::fs::read(&path).map_err(|_| errors.subtitle_read_failed.to_owned())?;
    let vtt = from_bytes(&bytes).map_err(|error| match error {
        SubtitleError::TooLarge => errors.subtitle_too_large.to_owned(),
        SubtitleError::Empty | SubtitleError::InvalidFormat | SubtitleError::InvalidName => {
            errors.subtitle_invalid.to_owned()
        }
    })?;
    let name = crate::media::display_name(&path);
    let chunks = split_chunks(id, &name, &vtt).map_err(|error| match error {
        SubtitleError::TooLarge => errors.subtitle_too_large.to_owned(),
        SubtitleError::Empty | SubtitleError::InvalidFormat | SubtitleError::InvalidName => {
            errors.subtitle_invalid.to_owned()
        }
    })?;
    let canonical = path.canonicalize().unwrap_or(path);
    Ok((canonical, name, chunks))
}

impl Worker {
    pub(super) fn share_subtitle(&mut self, path: Option<PathBuf>) {
        if self.view.role != Role::Host {
            return;
        }
        self.subtitle_id = self.subtitle_id.wrapping_add(1).max(1);
        let id = self.subtitle_id;
        let tx = self.subtitle_tx.clone();
        tokio::task::spawn_blocking(move || {
            let selected = path.or_else(|| {
                rfd::FileDialog::new()
                    .set_title(crate::i18n::text().errors.pick_subtitle_title)
                    .add_filter("SRT / WebVTT", &["srt", "vtt"])
                    .pick_file()
            });
            let result = selected
                .map(|path| load_subtitle_file(path, id))
                .transpose();
            let _ = tx.blocking_send(SubtitleLoad::External { id, result });
        });
    }

    pub(super) fn subtitle_event(&mut self, loaded: SubtitleLoad) {
        let id = match &loaded {
            SubtitleLoad::External { id, .. } | SubtitleLoad::Embedded { id, .. } => *id,
        };
        if self.view.role != Role::Host || id != self.subtitle_id {
            return;
        }
        match loaded {
            SubtitleLoad::External { result, .. } => match result {
                Ok(Some((path, name, chunks))) => {
                    self.view.error = None;
                    self.view.shared_subtitle = Some(name);
                    self.shared_subtitle = Some(SharedSubtitle { chunks });
                    self.player(player::Command::AddSubtitle(path));
                    self.queue_shared_subtitle();
                    self.drain_subtitle_outbox();
                }
                Ok(None) => {}
                Err(error) => {
                    self.view.error = Some(error);
                }
            },
            SubtitleLoad::Embedded { track, result, .. } => {
                if !self.view.connected || !self.host.guest_is_web() {
                    return;
                }
                match result {
                    Ok(chunks) => {
                        self.embedded_subtitle_cache.insert(track, chunks.clone());
                        self.queue_embedded_chunks(&chunks);
                        self.drain_subtitle_outbox();
                    }
                    Err(_) => {
                        self.subtitle_outbox
                            .push_back(Message::SubtitleFailed { track });
                        self.drain_subtitle_outbox();
                    }
                }
            }
        }
    }

    pub(super) fn request_embedded_subtitle(&mut self, track: u8) {
        if self.view.role != Role::Host || !self.view.connected || !self.host.guest_is_web() {
            return;
        }
        if let Some(cached) = self.embedded_subtitle_cache.get(&track).cloned() {
            self.queue_embedded_chunks(&cached);
            self.drain_subtitle_outbox();
            return;
        }
        let Some(embedded) = self.embedded_subtitles.clone() else {
            self.subtitle_outbox
                .push_back(Message::SubtitleFailed { track });
            self.drain_subtitle_outbox();
            return;
        };
        self.subtitle_id = self.subtitle_id.wrapping_add(1).max(1);
        let id = self.subtitle_id;
        let tx = self.subtitle_tx.clone();
        tokio::task::spawn_blocking(move || {
            let result = embedded.extract(track).and_then(|(name, vtt)| {
                split_chunks_for_track(id, &name, &vtt, Some(track))
                    .map_err(|_| "Falha ao fatiar legenda embutida.".to_owned())
            });
            let _ = tx.blocking_send(SubtitleLoad::Embedded { id, track, result });
        });
    }

    fn queue_embedded_chunks(&mut self, chunks: &[SubtitleChunk]) {
        self.subtitle_outbox
            .retain(|msg| !matches!(msg, Message::SubtitleChunk(c) if c.track.is_some()));
        for chunk in chunks {
            self.subtitle_outbox
                .push_back(Message::SubtitleChunk(Box::new(chunk.clone())));
        }
    }

    pub(super) fn clear_embedded_subtitles(&mut self) {
        self.embedded_subtitles = None;
        self.embedded_subtitle_cache.clear();
    }

    pub(super) fn clear_shared_subtitle(&mut self, notify: bool) {
        let had = self.shared_subtitle.take().is_some();
        self.view.shared_subtitle = None;
        self.subtitle_outbox.clear();
        if notify && had && self.host.can_send(&Message::SubtitleClear) {
            self.subtitle_outbox.push_back(Message::SubtitleClear);
            self.drain_subtitle_outbox();
        }
    }

    pub(super) fn queue_shared_subtitle(&mut self) {
        self.subtitle_outbox.clear();
        if !self.view.connected || !self.host.guest_is_web() {
            return;
        }
        if let Some(shared) = &self.shared_subtitle {
            for chunk in &shared.chunks {
                self.subtitle_outbox
                    .push_back(Message::SubtitleChunk(Box::new(chunk.clone())));
            }
        }
    }

    pub(super) fn drain_subtitle_outbox(&mut self) {
        if !self.view.connected || !self.host.guest_is_web() {
            self.subtitle_outbox.clear();
            return;
        }
        let Some(outgoing) = &self.outgoing else {
            return;
        };
        if drain_subtitle_outbox(&mut self.subtitle_outbox, outgoing) {
            self.disconnected();
        }
    }
}

fn drain_subtitle_outbox(outbox: &mut VecDeque<Message>, outgoing: &mpsc::Sender<Message>) -> bool {
    while outgoing.capacity() > OUTBOX_RESERVE {
        let Some(message) = outbox.pop_front() else {
            break;
        };
        match outgoing.try_send(message) {
            Ok(()) => {}
            Err(error) => {
                let lost = link_lost(&error);
                outbox.push_front(error.into_inner());
                return lost;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subtitle(index: u32) -> Message {
        Message::SubtitleChunk(Box::new(SubtitleChunk {
            id: 1,
            name: "filme.vtt".into(),
            index,
            total: 3,
            data: format!("WEBVTT {index}"),
            track: None,
        }))
    }

    fn index_of(message: &Message) -> u32 {
        match message {
            Message::SubtitleChunk(chunk) => chunk.index,
            other => panic!("expected a subtitle chunk, got {other:?}"),
        }
    }

    #[test]
    fn a_link_that_only_has_the_reserve_left_keeps_the_rest_of_the_outbox() {
        let (outgoing, mut receiver) = mpsc::channel(64);
        while outgoing.capacity() > OUTBOX_RESERVE + 1 {
            outgoing.try_send(subtitle(0)).unwrap();
        }
        let filled = 64 - outgoing.capacity();
        let mut outbox = VecDeque::from([subtitle(1), subtitle(2)]);
        assert!(!drain_subtitle_outbox(&mut outbox, &outgoing));
        assert_eq!(outbox.len(), 1);
        assert_eq!(index_of(&outbox[0]), 2);
        assert_eq!(outgoing.capacity(), OUTBOX_RESERVE);
        for _ in 0..filled {
            assert_eq!(index_of(&receiver.try_recv().unwrap()), 0);
        }
        assert_eq!(index_of(&receiver.try_recv().unwrap()), 1);
    }

    #[test]
    fn a_closed_link_is_lost_and_keeps_the_pending_chunk() {
        let (outgoing, receiver) = mpsc::channel(64);
        drop(receiver);
        let mut outbox = VecDeque::from([subtitle(1), subtitle(2)]);
        assert!(drain_subtitle_outbox(&mut outbox, &outgoing));
        assert_eq!(outbox.len(), 2);
        assert_eq!(index_of(&outbox[0]), 1);
    }

    #[test]
    fn an_open_link_drains_every_queued_chunk() {
        let (outgoing, mut receiver) = mpsc::channel(64);
        let mut outbox = VecDeque::from([subtitle(1), subtitle(2)]);
        assert!(!drain_subtitle_outbox(&mut outbox, &outgoing));
        assert!(outbox.is_empty());
        assert_eq!(index_of(&receiver.try_recv().unwrap()), 1);
        assert_eq!(index_of(&receiver.try_recv().unwrap()), 2);
    }

    fn loaded_chunks(id: u64) -> Vec<SubtitleChunk> {
        vec![SubtitleChunk {
            id,
            name: "filme.vtt".into(),
            index: 1,
            total: 1,
            data: "WEBVTT".into(),
            track: None,
        }]
    }

    #[test]
    fn a_result_from_an_older_subtitle_request_is_dropped() {
        let (player, commands) = player::Player::test_channel();
        let mut worker = Worker::new(player, std::time::Instant::now());
        worker.view.role = Role::Host;
        worker.subtitle_id = 7;
        worker.subtitle_event(SubtitleLoad::External {
            id: 6,
            result: Ok(Some((
                PathBuf::from("primeira.vtt"),
                "primeira.vtt".into(),
                loaded_chunks(6),
            ))),
        });
        assert!(worker.view.shared_subtitle.is_none());
        assert!(worker.shared_subtitle.is_none());
        assert!(commands.try_recv().is_err());
        worker.subtitle_event(SubtitleLoad::External {
            id: 7,
            result: Ok(Some((
                PathBuf::from("segunda.vtt"),
                "segunda.vtt".into(),
                loaded_chunks(7),
            ))),
        });
        assert_eq!(worker.view.shared_subtitle.as_deref(), Some("segunda.vtt"));
        assert!(matches!(
            commands.try_recv().unwrap(),
            player::Command::AddSubtitle(_)
        ));
    }
}
