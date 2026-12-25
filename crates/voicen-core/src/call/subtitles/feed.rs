//! The bounded feed between the call writer and the subtitle worker (spec 008
//! contracts/core-subtitles.md "Feed"; T-305).
//!
//! [`FeedSender`] is a [`SubtitleConsumer`]: the writer calls it on its own thread, and it
//! never waits. `Audio` and `Break` go through a bounded channel of `capacity` items with
//! `try_send`; when the channel is full the block is dropped and the track owes a `Break`
//! (`at` = the end of the last block the channel took for that track), sent before the
//! track's next `Audio`. `Started` and `Stopped` go on a separate unbounded path, so a full
//! channel never loses them. Each run is numbered: [`FeedReceiver::try_recv`] yields a run's
//! `Started` first, then its audio in the order sent, then its `Stopped`, and drops what is
//! left of a run that ended.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TrySendError};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::audio::SAMPLE_RATE;
use crate::call::capture::CaptureStamp;
use crate::call::events::Track;
use crate::call::session::{SubtitleConsumer, SubtitleEvent};

/// One item the receiver yields: a [`SubtitleEvent`] with its samples owned.
#[derive(Debug, Clone, PartialEq)]
pub enum FeedItem {
    Started,
    Audio {
        track: Track,
        at: CaptureStamp,
        samples: Vec<f32>,
    },
    Break {
        track: Track,
        at: CaptureStamp,
    },
    Stopped,
}

/// The unbounded path: a run's start and end, with the run's number.
enum Control {
    Started(u64),
    Stopped(u64),
}

/// A bounded feed: the sender for the call session's [`SubtitleConsumer`] slot and the
/// receiver for the thread that reads it. `capacity` (at least 1) is the number of `Audio`
/// and `Break` items the channel holds.
pub fn feed_channel(capacity: usize) -> (FeedSender, FeedReceiver) {
    let (audio_tx, audio_rx) = mpsc::sync_channel(capacity.max(1));
    let (control_tx, control_rx) = mpsc::channel();
    let sender = FeedSender {
        out: Mutex::new(Out {
            audio: audio_tx,
            control: control_tx,
            run: 0,
            open: false,
            tracks: [TrackOut::default(), TrackOut::default()],
        }),
    };
    let receiver = FeedReceiver {
        inner: Mutex::new(In {
            audio: audio_rx,
            control: control_rx,
            open: None,
            control_ahead: None,
            audio_ahead: None,
        }),
    };
    (sender, receiver)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn slot(track: Track) -> usize {
    match track {
        Track::Mic => 0,
        Track::System => 1,
    }
}

/// The writer's end of a [`feed_channel`]. Only the writer thread calls it, so its lock is
/// never contended by the receiver.
pub struct FeedSender {
    out: Mutex<Out>,
}

struct Out {
    audio: SyncSender<(u64, FeedItem)>,
    control: Sender<Control>,
    /// The number of the current (or the last) run.
    run: u64,
    /// A run is open: between a `Started` and its `Stopped`.
    open: bool,
    tracks: [TrackOut; 2],
}

/// One track's state in the current run.
#[derive(Default)]
struct TrackOut {
    /// The end of the last `Audio` the channel took since the run began or the track's last
    /// `Break`.
    last_end: Option<CaptureStamp>,
    /// A `Break` the track owes, with its time: sent before the track's next `Audio`.
    owed: Option<CaptureStamp>,
}

impl Out {
    fn track(&mut self, track: Track) -> Option<&mut TrackOut> {
        self.tracks.get_mut(slot(track))
    }

    /// `Ok(true)` when the channel took the item, `Ok(false)` when it was full; `Err` when
    /// the receiver is gone.
    fn try_send(&self, item: FeedItem) -> Result<bool, ()> {
        match self.audio.try_send((self.run, item)) {
            Ok(()) => Ok(true),
            Err(TrySendError::Full(_)) => Ok(false),
            Err(TrySendError::Disconnected(_)) => Err(()),
        }
    }

    fn stop(&mut self) {
        if self.open {
            self.open = false;
            // A receiver that is gone has nothing to end.
            let _ = self.control.send(Control::Stopped(self.run));
        }
    }

    fn start(&mut self) {
        self.stop();
        self.run = self.run.wrapping_add(1);
        self.open = true;
        self.tracks = [TrackOut::default(), TrackOut::default()];
        let _ = self.control.send(Control::Started(self.run));
    }

    fn brk(&mut self, track: Track, at: CaptureStamp) {
        let Some(state) = self.track(track) else {
            return;
        };
        if state.owed.is_some() {
            // The owed break already stands before everything since; it keeps its time.
            return;
        }
        state.last_end = None;
        match self.try_send(FeedItem::Break { track, at }) {
            Ok(true) | Err(()) => {}
            Ok(false) => {
                if let Some(state) = self.track(track) {
                    state.owed = Some(at);
                }
            }
        }
    }

    fn audio(&mut self, track: Track, at: CaptureStamp, samples: &[f32]) {
        let Some(owed) = self.track(track).map(|state| state.owed) else {
            return;
        };
        if let Some(owed) = owed {
            match self.try_send(FeedItem::Break { track, at: owed }) {
                Ok(true) => {
                    if let Some(state) = self.track(track) {
                        state.owed = None;
                        state.last_end = None;
                    }
                }
                // Still no room: this block is dropped too, the break stays owed.
                Ok(false) | Err(()) => return,
            }
        }
        let item = FeedItem::Audio {
            track,
            at,
            samples: samples.to_vec(),
        };
        let taken = self.try_send(item);
        let Some(state) = self.track(track) else {
            return;
        };
        match taken {
            Ok(true) => {
                let ns =
                    (samples.len() as u64).saturating_mul(1_000_000_000) / u64::from(SAMPLE_RATE);
                state.last_end = Some(CaptureStamp(at.0.saturating_add(ns)));
            }
            // Dropped: a break is owed when the channel took something since the last one.
            Ok(false) => state.owed = state.last_end.take(),
            Err(()) => {}
        }
    }
}

impl SubtitleConsumer for FeedSender {
    fn event(&self, event: SubtitleEvent<'_>) {
        let mut out = lock(&self.out);
        match event {
            SubtitleEvent::Started => out.start(),
            SubtitleEvent::Stopped => out.stop(),
            SubtitleEvent::Audio { track, at, samples } if out.open => {
                out.audio(track, at, samples)
            }
            SubtitleEvent::Break { track, at } if out.open => out.brk(track, at),
            // Nothing is fed outside a run.
            SubtitleEvent::Audio { .. } | SubtitleEvent::Break { .. } => {}
        }
    }
}

/// The reading end of a [`feed_channel`].
pub struct FeedReceiver {
    inner: Mutex<In>,
}

struct In {
    audio: Receiver<(u64, FeedItem)>,
    control: Receiver<Control>,
    /// The run whose `Started` was yielded and whose `Stopped` was not.
    open: Option<u64>,
    /// A control item read but not yet yielded.
    control_ahead: Option<Control>,
    /// An item of a later run read while the current one was still open.
    audio_ahead: Option<(u64, FeedItem)>,
}

impl In {
    fn peek_control(&mut self) -> bool {
        if self.control_ahead.is_none() {
            self.control_ahead = self.control.try_recv().ok();
        }
        self.control_ahead.is_some()
    }

    fn next_audio(&mut self) -> Option<(u64, FeedItem)> {
        self.audio_ahead
            .take()
            .or_else(|| self.audio.try_recv().ok())
    }
}

impl FeedReceiver {
    /// The next item, or `None` when nothing is ready. Never blocks.
    pub fn try_recv(&self) -> Option<FeedItem> {
        let mut inner = lock(&self.inner);
        loop {
            let Some(run) = inner.open else {
                inner.peek_control();
                match inner.control_ahead.take()? {
                    Control::Started(started) => {
                        inner.open = Some(started);
                        return Some(FeedItem::Started);
                    }
                    // A run's end with no start yielded: nothing to end.
                    Control::Stopped(_) => continue,
                }
            };
            // The control path is read before the audio channel: whatever the sender sent
            // before a `Stopped` seen here is already in the channel.
            let ended = inner.peek_control();
            match inner.next_audio() {
                Some((of, item)) if of == run => return Some(item),
                // What is left of an earlier run.
                Some((of, _)) if of < run => continue,
                Some(later) => {
                    // The sender began a later run, so this one's end is on the control path.
                    inner.audio_ahead = Some(later);
                    inner.peek_control();
                }
                None if !ended => return None,
                None => {}
            }
            inner.open = None;
            if matches!(inner.control_ahead, Some(Control::Stopped(of)) if of == run) {
                inner.control_ahead = None;
            }
            return Some(FeedItem::Stopped);
        }
    }
}
