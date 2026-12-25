//! The subtitle board and the view state (spec 008, data-model "Board", contracts
//! core-subtitles "Display port", contracts ipc `SubtitleView`; T-311).
//!
//! [`Board`] is pure (no thread, no clock, no I/O) and is the only source of the view's
//! entries. [`ViewState`] owns the whole [`SubtitleView`] behind one mutex and is the only
//! caller of [`SubtitleDisplay`]: each change, its `rev` and its display call happen in one
//! critical section, so the display receives the revs in call order.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard};

use serde::Serialize;

use crate::call::capture::CaptureStamp;
use crate::call::events::{FailReason, Track};
use crate::call::indicator::{IndicatorTick, IndicatorWarning};
use crate::i18n::{
    text, UiLanguage, SUBTITLES_REASON_ENGINE_NOT_SET_UP, SUBTITLES_REASON_KEY,
    SUBTITLES_REASON_NETWORK, SUBTITLES_REASON_PROVIDER, SUBTITLES_REASON_SKIPPED,
    SUBTITLES_REASON_STORAGE, SUBTITLES_REASON_TIMEOUT,
};

/// Which phrase an event is about: its track, the worker's `seq` (one count for both
/// tracks) and its start on the capture clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PhraseKey {
    pub track: Track,
    pub seq: u64,
    pub start: CaptureStamp,
}

/// Why a phrase has no text: an engine failure, or a phrase the queue skipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhraseFailure {
    Engine(FailReason),
    Skipped,
}

impl PhraseFailure {
    /// The reason, ready for display, in `lang`.
    pub fn reason_text(self, lang: UiLanguage) -> String {
        let id = match self {
            PhraseFailure::Engine(FailReason::Key) => SUBTITLES_REASON_KEY,
            PhraseFailure::Engine(FailReason::Network) => SUBTITLES_REASON_NETWORK,
            PhraseFailure::Engine(FailReason::Timeout) => SUBTITLES_REASON_TIMEOUT,
            PhraseFailure::Engine(FailReason::Provider) => SUBTITLES_REASON_PROVIDER,
            PhraseFailure::Engine(FailReason::Storage) => SUBTITLES_REASON_STORAGE,
            PhraseFailure::Engine(FailReason::EngineNotSetUp) => SUBTITLES_REASON_ENGINE_NOT_SET_UP,
            PhraseFailure::Skipped => SUBTITLES_REASON_SKIPPED,
        };
        text(lang, id, &[])
    }
}

/// One entry the board keeps (the view adds the rendered texts).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardEntry {
    Line {
        id: u64,
        track: Track,
        start: CaptureStamp,
        seq: u64,
        text: String,
    },
    Failed {
        id: u64,
        track: Track,
        start: CaptureStamp,
        seq: u64,
        count: u32,
        failure: PhraseFailure,
    },
    Waiting {
        id: u64,
        track: Track,
        start: CaptureStamp,
    },
}

/// A filled entry (a line or a failure mark) and when it was filled last.
#[derive(Debug)]
struct Kept {
    id: u64,
    fill: u64,
    track: Track,
    start: CaptureStamp,
    seq: u64,
    body: KeptBody,
}

#[derive(Debug)]
enum KeptBody {
    Line(String),
    Failed { count: u32, failure: PhraseFailure },
}

/// The per-track state: the pending phrases, the waiting mark's id and the open run.
#[derive(Debug, Default)]
struct Lane {
    /// `(start, seq)` of every `Waiting` or `Sent` phrase; the mark sits at the first.
    pending: BTreeSet<(CaptureStamp, u64)>,
    /// The id of the waiting mark, kept while `pending` is not empty.
    waiting_id: Option<u64>,
    /// The id of the failure mark a next failure of this track joins (rules 2 and 3).
    open_run: Option<u64>,
}

/// The pure rules of data-model "Board": no thread, no clock, no I/O.
#[derive(Debug)]
pub struct Board {
    limit: usize,
    /// The next entry id; never reset, so ids never repeat for the life of the board.
    next_id: u64,
    /// The fill counter (rules 2 and 4): each line and each failure counts as a new fill.
    next_fill: u64,
    kept: Vec<Kept>,
    mic: Lane,
    system: Lane,
}

impl Board {
    pub fn new(limit: usize) -> Board {
        Board {
            limit,
            next_id: 1,
            next_fill: 0,
            kept: Vec::new(),
            mic: Lane::default(),
            system: Lane::default(),
        }
    }

    /// The phrase is `Waiting` or `Sent`.
    pub fn waiting(&mut self, key: PhraseKey) {
        let id = self.next_id;
        let lane = self.lane_mut(key.track);
        lane.pending.insert((key.start, key.seq));
        if lane.waiting_id.is_none() {
            lane.waiting_id = Some(id);
            self.next_id += 1;
        }
    }

    /// The phrase has text.
    pub fn recognised(&mut self, key: PhraseKey, text: String) {
        self.leave_pending(key);
        self.lane_mut(key.track).open_run = None;
        let id = self.take_id();
        let fill = self.take_fill();
        self.kept.push(Kept {
            id,
            fill,
            track: key.track,
            start: key.start,
            seq: key.seq,
            body: KeptBody::Line(text),
        });
        self.enforce_limit();
    }

    /// The phrase failed or was skipped.
    pub fn failed(&mut self, key: PhraseKey, failure: PhraseFailure) {
        self.leave_pending(key);
        let fill = self.take_fill();
        let run = self.lane_mut(key.track).open_run;
        let joined = run
            .and_then(|id| self.kept.iter_mut().find(|k| k.id == id))
            .and_then(|k| match &mut k.body {
                KeptBody::Failed {
                    count,
                    failure: reason,
                } => {
                    *count = count.saturating_add(1);
                    *reason = failure;
                    k.start = key.start;
                    k.seq = key.seq;
                    k.fill = fill;
                    Some(())
                }
                KeptBody::Line(_) => None,
            })
            .is_some();
        if !joined {
            let id = self.take_id();
            self.kept.push(Kept {
                id,
                fill,
                track: key.track,
                start: key.start,
                seq: key.seq,
                body: KeptBody::Failed { count: 1, failure },
            });
            self.lane_mut(key.track).open_run = Some(id);
        }
        self.enforce_limit();
    }

    /// The phrase is `Empty` or `Discarded`: it leaves the waiting set and makes no entry.
    pub fn settled(&mut self, key: PhraseKey) {
        self.leave_pending(key);
    }

    /// A lowered limit drops the oldest-filled entries at once; a raised one brings nothing
    /// back.
    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit;
        self.enforce_limit();
    }

    /// Empties the board: entries, waiting marks, pending phrases and open runs. Ids go on.
    pub fn clear(&mut self) {
        self.kept.clear();
        self.mic = Lane::default();
        self.system = Lane::default();
    }

    /// The kept entries plus the waiting marks, sorted by (start, mic before system, seq).
    pub fn entries(&self) -> Vec<BoardEntry> {
        let mut out: Vec<(CaptureStamp, u8, u64, BoardEntry)> = self
            .kept
            .iter()
            .map(|k| {
                let entry = match &k.body {
                    KeptBody::Line(text) => BoardEntry::Line {
                        id: k.id,
                        track: k.track,
                        start: k.start,
                        seq: k.seq,
                        text: text.clone(),
                    },
                    KeptBody::Failed { count, failure } => BoardEntry::Failed {
                        id: k.id,
                        track: k.track,
                        start: k.start,
                        seq: k.seq,
                        count: *count,
                        failure: *failure,
                    },
                };
                (k.start, track_rank(k.track), k.seq, entry)
            })
            .collect();
        for track in [Track::Mic, Track::System] {
            let lane = self.lane(track);
            if let (Some(id), Some(&(start, seq))) = (lane.waiting_id, lane.pending.first()) {
                out.push((
                    start,
                    track_rank(track),
                    seq,
                    BoardEntry::Waiting { id, track, start },
                ));
            }
        }
        out.sort_by_key(|(start, rank, seq, _)| (*start, *rank, *seq));
        out.into_iter().map(|(_, _, _, entry)| entry).collect()
    }

    fn lane(&self, track: Track) -> &Lane {
        match track {
            Track::Mic => &self.mic,
            Track::System => &self.system,
        }
    }

    fn lane_mut(&mut self, track: Track) -> &mut Lane {
        match track {
            Track::Mic => &mut self.mic,
            Track::System => &mut self.system,
        }
    }

    fn take_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn take_fill(&mut self) -> u64 {
        let fill = self.next_fill;
        self.next_fill += 1;
        fill
    }

    fn leave_pending(&mut self, key: PhraseKey) {
        let lane = self.lane_mut(key.track);
        lane.pending.remove(&(key.start, key.seq));
        if lane.pending.is_empty() {
            lane.waiting_id = None;
        }
    }

    /// Rule 4: keeps the `limit` entries filled last. An evicted mark ends its run, so the
    /// next failure of its track starts a new mark (decisions #508).
    fn enforce_limit(&mut self) {
        while self.kept.len() > self.limit {
            let Some(oldest) = self
                .kept
                .iter()
                .enumerate()
                .min_by_key(|(_, k)| k.fill)
                .map(|(i, _)| i)
            else {
                return;
            };
            let evicted = self.kept.remove(oldest);
            let lane = self.lane_mut(evicted.track);
            if lane.open_run == Some(evicted.id) {
                lane.open_run = None;
            }
        }
    }
}

/// Mic before system (rule 5).
fn track_rank(track: Track) -> u8 {
    match track {
        Track::Mic => 0,
        Track::System => 1,
    }
}

/// One entry of the wire view (contracts/ipc.md `Entry`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SubtitleEntry {
    Line {
        id: u64,
        track: Track,
        text: String,
    },
    Failed {
        id: u64,
        track: Track,
        count: u32,
        reason: String,
    },
    Waiting {
        id: u64,
        track: Track,
    },
}

impl SubtitleEntry {
    /// `entry` with its reason rendered in `lang`.
    fn of(entry: BoardEntry, lang: UiLanguage) -> SubtitleEntry {
        match entry {
            BoardEntry::Line {
                id, track, text, ..
            } => SubtitleEntry::Line { id, track, text },
            BoardEntry::Failed {
                id,
                track,
                count,
                failure,
                ..
            } => SubtitleEntry::Failed {
                id,
                track,
                count,
                reason: failure.reason_text(lang),
            },
            BoardEntry::Waiting { id, track, .. } => SubtitleEntry::Waiting { id, track },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleStyle {
    pub font_px: u32,
    pub opacity: u32,
    pub click_through: bool,
}

/// The whole state of the subtitle window (`subtitles://view`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleView {
    pub rev: u64,
    pub lang: UiLanguage,
    pub entries: Vec<SubtitleEntry>,
    pub recording: bool,
    pub warnings: Vec<IndicatorWarning>,
    pub style: SubtitleStyle,
}

/// The port to the window. Called under the view lock: it must not block or call back.
pub trait SubtitleDisplay: Send + Sync {
    fn open(&self, view: SubtitleView);
    fn update(&self, view: SubtitleView);
    fn levels(&self, tick: IndicatorTick);
    fn close(&self);
}

/// A phrase transition handed to [`ViewState::phrase`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhraseEvent {
    Waiting(PhraseKey),
    Recognised(PhraseKey, String),
    Failed(PhraseKey, PhraseFailure),
    Settled(PhraseKey),
}

/// Everything the view holds, behind the [`ViewState`] mutex.
struct Inner {
    board: Board,
    /// The rev of the last view sent; never reset, so it grows for the life of the state.
    rev: u64,
    generation: u64,
    open: bool,
    lang: UiLanguage,
    recording: bool,
    warnings: Vec<IndicatorWarning>,
    style: SubtitleStyle,
}

impl Inner {
    /// The next view: `rev` is incremented here, under the caller's guard.
    fn next_view(&mut self) -> SubtitleView {
        self.rev += 1;
        let lang = self.lang;
        SubtitleView {
            rev: self.rev,
            lang,
            entries: self
                .board
                .entries()
                .into_iter()
                .map(|e| SubtitleEntry::of(e, lang))
                .collect(),
            recording: self.recording,
            warnings: self.warnings.clone(),
            style: self.style,
        }
    }
}

/// The one owner of the view and the only caller of [`SubtitleDisplay`]: every change and
/// its display call happen in one critical section, so `rev` grows in call order.
pub struct ViewState {
    display: Arc<dyn SubtitleDisplay>,
    inner: Mutex<Inner>,
}

impl ViewState {
    pub fn new(
        display: Arc<dyn SubtitleDisplay>,
        lang: UiLanguage,
        limit: usize,
        style: SubtitleStyle,
    ) -> ViewState {
        ViewState {
            display,
            inner: Mutex::new(Inner {
                board: Board::new(limit),
                rev: 0,
                generation: 0,
                open: false,
                lang,
                recording: false,
                warnings: Vec::new(),
                style,
            }),
        }
    }

    /// Starts generation `generation`: an empty board, `display.open` with the next rev.
    pub fn open(&self, generation: u64) {
        let mut inner = self.lock();
        inner.board.clear();
        inner.generation = generation;
        inner.open = true;
        let view = inner.next_view();
        self.display.open(view);
    }

    /// Ends generation `generation`: the board is cleared and `display.close` is called.
    /// Another generation: nothing happens.
    pub fn close(&self, generation: u64) {
        let mut inner = self.lock();
        if !inner.open || inner.generation != generation {
            return;
        }
        inner.board.clear();
        inner.open = false;
        self.display.close();
    }

    /// A phrase transition of `generation`; of any other generation: nothing happens.
    pub fn phrase(&self, generation: u64, event: PhraseEvent) {
        let mut inner = self.lock();
        if !inner.open || inner.generation != generation {
            return;
        }
        match event {
            PhraseEvent::Waiting(key) => inner.board.waiting(key),
            PhraseEvent::Recognised(key, text) => inner.board.recognised(key, text),
            PhraseEvent::Failed(key, failure) => inner.board.failed(key, failure),
            PhraseEvent::Settled(key) => inner.board.settled(key),
        }
        self.publish(&mut inner);
    }

    pub fn set_recording(&self, recording: bool) {
        self.change(|inner| inner.recording = recording);
    }

    pub fn set_warnings(&self, warnings: Vec<IndicatorWarning>) {
        self.change(|inner| inner.warnings = warnings);
    }

    pub fn set_lang(&self, lang: UiLanguage) {
        self.change(|inner| inner.lang = lang);
    }

    pub fn set_style(&self, style: SubtitleStyle) {
        self.change(|inner| inner.style = style);
    }

    pub fn set_limit(&self, limit: usize) {
        self.change(|inner| inner.board.set_limit(limit));
    }

    /// Applies `apply` and, while the window is open, sends the next view, all under one
    /// guard. While closed the value is kept for the next `open` and nothing is called.
    fn change(&self, apply: impl FnOnce(&mut Inner)) {
        let mut inner = self.lock();
        apply(&mut inner);
        if inner.open {
            self.publish(&mut inner);
        }
    }

    /// Sends the next view; the caller holds the guard, so rev order is call order.
    fn publish(&self, inner: &mut MutexGuard<'_, Inner>) {
        let view = inner.next_view();
        self.display.update(view);
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call::events::CallWarning;
    use crate::i18n::{text, WARNING_LOW_DISK};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    // ---- helpers ------------------------------------------------------------------

    fn key(track: Track, seq: u64, start_ms: u64) -> PhraseKey {
        PhraseKey {
            track,
            seq,
            start: CaptureStamp::from_ms(start_ms),
        }
    }

    fn mic(seq: u64, start_ms: u64) -> PhraseKey {
        key(Track::Mic, seq, start_ms)
    }

    fn sys(seq: u64, start_ms: u64) -> PhraseKey {
        key(Track::System, seq, start_ms)
    }

    fn line(b: &mut Board, k: PhraseKey) {
        b.recognised(k, format!("text {}", k.seq));
    }

    fn fail(b: &mut Board, k: PhraseKey) {
        b.failed(k, PhraseFailure::Engine(FailReason::Network));
    }

    fn id_of(e: &BoardEntry) -> u64 {
        match e {
            BoardEntry::Line { id, .. }
            | BoardEntry::Failed { id, .. }
            | BoardEntry::Waiting { id, .. } => *id,
        }
    }

    fn start_of(e: &BoardEntry) -> u64 {
        match e {
            BoardEntry::Line { start, .. }
            | BoardEntry::Failed { start, .. }
            | BoardEntry::Waiting { start, .. } => start.ns() / 1_000_000,
        }
    }

    /// `L<seq>` line, `F<seq>xN` failure mark (seq of its newest phrase), `W<track>` waiting.
    fn shape(entries: &[BoardEntry]) -> Vec<String> {
        entries
            .iter()
            .map(|e| match e {
                BoardEntry::Line { seq, .. } => format!("L{seq}"),
                BoardEntry::Failed { seq, count, .. } => format!("F{seq}x{count}"),
                BoardEntry::Waiting { track, .. } => format!("W{}", track.as_str()),
            })
            .collect()
    }

    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ---- Board rules (data-model "Board" 1-6) -----------------------------------------

    /// Rule 1: `Empty` and `Discarded` (`settled`) never become entries, and a settled
    /// phrase leaves the waiting set.
    #[test]
    fn rule1_settled_phrases_make_no_entry_and_leave_the_waiting_set() {
        let mut b = Board::new(3);
        b.waiting(mic(1, 1000));
        b.waiting(sys(2, 1500));
        b.settled(mic(1, 1000));
        b.settled(sys(2, 1500));
        assert_eq!(b.entries(), Vec::new());
    }

    /// Rule 2: a failure joins the last entry of its track when that entry is a mark: the
    /// mark takes the new start and reason, the count grows, and it counts as filled now.
    #[test]
    fn rule2_failure_joins_the_open_mark_of_its_track() {
        let mut b = Board::new(3);
        b.failed(mic(1, 1000), PhraseFailure::Engine(FailReason::Key));
        let first_id = b.entries().first().map(id_of);
        b.failed(mic(2, 2000), PhraseFailure::Engine(FailReason::Network));
        let entries = b.entries();
        assert_eq!(shape(&entries), vec!["F2x2"]);
        let Some(BoardEntry::Failed {
            start,
            failure,
            count,
            ..
        }) = entries.first()
        else {
            panic!("no failure mark: {entries:?}");
        };
        assert_eq!(*start, CaptureStamp::from_ms(2000));
        assert_eq!(*failure, PhraseFailure::Engine(FailReason::Network));
        assert_eq!(*count, 2);
        assert_eq!(entries.first().map(id_of), first_id, "a mark keeps its id");
    }

    /// Rule 2, "counts as filled now": a mark that grew is not the oldest-filled entry.
    #[test]
    fn rule2_a_grown_mark_counts_as_filled_now_for_the_limit() {
        let mut b = Board::new(2);
        fail(&mut b, mic(1, 1000)); // mark M
        line(&mut b, sys(2, 2000)); // S1
        fail(&mut b, mic(3, 3000)); // joins M: M is now filled last
        line(&mut b, sys(4, 4000)); // S2 evicts the oldest-filled: S1, not M
        assert_eq!(shape(&b.entries()), vec!["F3x2", "L4"]);
    }

    /// Rule 3: a recognised phrase of a track ends that track's run of failures.
    #[test]
    fn rule3_a_recognised_phrase_ends_the_run_of_its_track() {
        let mut b = Board::new(4);
        fail(&mut b, mic(1, 1000));
        line(&mut b, mic(2, 2000));
        fail(&mut b, mic(3, 3000));
        assert_eq!(shape(&b.entries()), vec!["F1x1", "L2", "F3x1"]);
    }

    /// Rule 3: lines of the other track do not end the run.
    #[test]
    fn rule3_a_line_of_the_other_track_leaves_the_run_open() {
        let mut b = Board::new(4);
        fail(&mut b, mic(1, 1000));
        line(&mut b, sys(2, 2000));
        fail(&mut b, mic(3, 3000));
        assert_eq!(shape(&b.entries()), vec!["L2", "F3x2"]);
    }

    /// Rule 4: only the `limit` entries filled last are kept, by fill order and not by
    /// start (the evicted one has a later start than a kept one).
    #[test]
    fn rule4_keeps_the_entries_filled_last() {
        let mut b = Board::new(3);
        line(&mut b, mic(1, 3000)); // filled first
        line(&mut b, mic(2, 1000));
        line(&mut b, mic(3, 2000));
        line(&mut b, mic(4, 4000)); // evicts seq 1 (start 3000), not seq 2 (start 1000)
        assert_eq!(shape(&b.entries()), vec!["L2", "L3", "L4"]);
    }

    /// Rule 4, failure branch: lowering the limit drops the oldest-filled at once.
    #[test]
    fn rule4_a_lowered_limit_drops_the_oldest_filled_at_once() {
        let mut b = Board::new(3);
        line(&mut b, mic(1, 3000));
        line(&mut b, mic(2, 1000));
        line(&mut b, mic(3, 2000));
        b.set_limit(2);
        assert_eq!(
            shape(&b.entries()),
            vec!["L3", "L2"].into_iter().rev().collect::<Vec<_>>()
        );
        // raising it again brings nothing back
        b.set_limit(4);
        assert_eq!(shape(&b.entries()), vec!["L2", "L3"]);
    }

    /// Decisions #508: a failure mark evicted by the limit, then another failure of its
    /// track, starts a new mark with count 1 (a new id: ids never repeat).
    #[test]
    fn an_evicted_failure_mark_is_not_joined_by_the_next_failure() {
        let mut b = Board::new(2);
        fail(&mut b, mic(1, 1000));
        let old_id = b.entries().first().map(id_of);
        line(&mut b, sys(2, 2000));
        line(&mut b, sys(3, 3000)); // evicts the mark
        assert_eq!(shape(&b.entries()), vec!["L2", "L3"]);
        fail(&mut b, mic(4, 4000));
        let entries = b.entries();
        assert_eq!(shape(&entries), vec!["L3", "F4x1"]);
        assert_ne!(entries.get(1).map(id_of), old_id);
    }

    /// Rule 5: sorted by start, then mic before system, then seq; a late answer takes its
    /// place by start.
    #[test]
    fn rule5_sorted_by_start_then_track_then_seq() {
        let mut b = Board::new(4);
        line(&mut b, sys(5, 1000));
        line(&mut b, mic(6, 1000));
        line(&mut b, mic(3, 1000));
        line(&mut b, mic(9, 500)); // a late answer with the earliest start
        assert_eq!(shape(&b.entries()), vec!["L9", "L3", "L6", "L5"]);
        let starts: Vec<u64> = b.entries().iter().map(start_of).collect();
        assert_eq!(starts, vec![500, 1000, 1000, 1000]);
    }

    /// Rule 6: `clear` empties the board, waiting marks included, and the pending set is
    /// forgotten (a late answer of the old run does not bring a waiting mark back).
    #[test]
    fn rule6_clear_empties_the_board() {
        let mut b = Board::new(3);
        line(&mut b, mic(1, 1000));
        fail(&mut b, sys(2, 2000));
        b.waiting(mic(3, 3000));
        b.clear();
        assert_eq!(b.entries(), Vec::new());
        b.settled(mic(3, 3000));
        assert_eq!(b.entries(), Vec::new());
    }

    /// Waiting marks: at most one per track, at the oldest pending start, outside the limit.
    #[test]
    fn waiting_marks_are_one_per_track_at_the_oldest_pending_start() {
        let mut b = Board::new(2);
        b.waiting(mic(2, 2000));
        b.waiting(mic(1, 1000));
        b.waiting(sys(3, 1500));
        let entries = b.entries();
        assert_eq!(shape(&entries), vec!["Wmic", "Wsystem"]);
        assert_eq!(
            entries.iter().map(start_of).collect::<Vec<_>>(),
            vec![1000, 1500]
        );
        // the oldest pending is answered: the mark moves to the next pending phrase
        line(&mut b, mic(1, 1000));
        let entries = b.entries();
        assert_eq!(shape(&entries), vec!["L1", "Wsystem", "Wmic"]);
        assert_eq!(
            entries.iter().map(start_of).collect::<Vec<_>>(),
            vec![1000, 1500, 2000]
        );
    }

    /// Waiting marks do not count towards the limit.
    #[test]
    fn waiting_marks_do_not_count_towards_the_limit() {
        let mut b = Board::new(2);
        b.waiting(mic(10, 9000));
        b.waiting(sys(11, 9500));
        line(&mut b, mic(1, 1000));
        line(&mut b, sys(2, 2000));
        assert_eq!(shape(&b.entries()), vec!["L1", "L2", "Wmic", "Wsystem"]);
    }

    /// Entry ids are unique among the entries shown.
    #[test]
    fn entry_ids_are_unique() {
        let mut b = Board::new(4);
        line(&mut b, mic(1, 1000));
        fail(&mut b, sys(2, 2000));
        b.waiting(mic(3, 3000));
        b.waiting(sys(4, 4000));
        let mut ids: Vec<u64> = b.entries().iter().map(id_of).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 4);
    }

    // ---- reason texts ---------------------------------------------------------------

    fn all_failures() -> Vec<PhraseFailure> {
        vec![
            PhraseFailure::Engine(FailReason::Key),
            PhraseFailure::Engine(FailReason::Network),
            PhraseFailure::Engine(FailReason::Timeout),
            PhraseFailure::Engine(FailReason::Provider),
            PhraseFailure::Engine(FailReason::Storage),
            PhraseFailure::Engine(FailReason::EngineNotSetUp),
            PhraseFailure::Skipped,
        ]
    }

    /// Every failure renders a real text in en and ru: not empty, not the id, and the two
    /// languages differ.
    #[test]
    fn every_failure_has_a_reason_text_in_both_languages() {
        for f in all_failures() {
            let en = f.reason_text(UiLanguage::En);
            let ru = f.reason_text(UiLanguage::Ru);
            assert!(!en.trim().is_empty(), "{f:?} en empty");
            assert!(!ru.trim().is_empty(), "{f:?} ru empty");
            assert!(!en.starts_with("subtitles."), "{f:?} en shows an id: {en}");
            assert!(!ru.starts_with("subtitles."), "{f:?} ru shows an id: {ru}");
            assert_ne!(en, ru, "{f:?}");
        }
    }

    /// The seven reasons are told apart.
    #[test]
    fn the_seven_reason_texts_are_distinct() {
        let mut texts: Vec<String> = all_failures()
            .into_iter()
            .map(|f| f.reason_text(UiLanguage::En))
            .collect();
        texts.sort();
        texts.dedup();
        assert_eq!(texts.len(), 7);
    }

    // ---- ViewState with a recording display -----------------------------------------------

    #[derive(Debug, Clone, PartialEq)]
    enum Call {
        Open(SubtitleView),
        Update(SubtitleView),
        Close,
    }

    #[derive(Default)]
    struct Recorder {
        calls: Mutex<Vec<Call>>,
    }

    impl SubtitleDisplay for Recorder {
        fn open(&self, view: SubtitleView) {
            lock(&self.calls).push(Call::Open(view));
        }
        fn update(&self, view: SubtitleView) {
            lock(&self.calls).push(Call::Update(view));
        }
        fn levels(&self, _tick: IndicatorTick) {}
        fn close(&self) {
            lock(&self.calls).push(Call::Close);
        }
    }

    impl Recorder {
        fn calls(&self) -> Vec<Call> {
            lock(&self.calls).clone()
        }
        fn revs(&self) -> Vec<u64> {
            self.calls()
                .iter()
                .filter_map(|c| match c {
                    Call::Open(v) | Call::Update(v) => Some(v.rev),
                    Call::Close => None,
                })
                .collect()
        }
        fn last_view(&self) -> Option<SubtitleView> {
            self.calls().into_iter().rev().find_map(|c| match c {
                Call::Open(v) | Call::Update(v) => Some(v),
                Call::Close => None,
            })
        }
    }

    fn style(font_px: u32) -> SubtitleStyle {
        SubtitleStyle {
            font_px,
            opacity: 80,
            click_through: false,
        }
    }

    fn view_state(limit: usize) -> (Arc<Recorder>, ViewState) {
        let rec = Arc::new(Recorder::default());
        let vs = ViewState::new(rec.clone(), UiLanguage::En, limit, style(18));
        (rec, vs)
    }

    /// Rule 6 at the display: after `close` a late answer of that generation calls nothing,
    /// so it never opens the window.
    #[test]
    fn rule6_a_late_answer_after_close_calls_nothing_on_the_display() {
        let (rec, vs) = view_state(3);
        vs.open(1);
        vs.phrase(1, PhraseEvent::Waiting(mic(1, 1000)));
        vs.close(1);
        let before = rec.calls();
        vs.phrase(1, PhraseEvent::Recognised(mic(1, 1000), "late".into()));
        vs.phrase(1, PhraseEvent::Failed(mic(2, 2000), PhraseFailure::Skipped));
        vs.phrase(1, PhraseEvent::Settled(mic(3, 3000)));
        assert_eq!(rec.calls(), before);
        assert_eq!(before.last(), Some(&Call::Close));
    }

    /// Rule 6: an answer for a generation that was never opened does not open the window.
    #[test]
    fn rule6_an_answer_before_any_open_calls_nothing() {
        let (rec, vs) = view_state(3);
        vs.phrase(1, PhraseEvent::Recognised(mic(1, 1000), "early".into()));
        vs.set_recording(true);
        assert_eq!(rec.calls(), Vec::new());
    }

    /// Rule 6: an answer of an older generation, after a newer one opened, changes nothing
    /// and calls nothing; the new generation starts with an empty window.
    #[test]
    fn rule6_an_answer_of_an_old_generation_is_dropped() {
        let (rec, vs) = view_state(3);
        vs.open(1);
        vs.phrase(1, PhraseEvent::Recognised(mic(1, 1000), "old".into()));
        vs.close(1);
        vs.open(2);
        let before = rec.calls();
        vs.phrase(1, PhraseEvent::Recognised(mic(2, 2000), "older".into()));
        assert_eq!(rec.calls(), before);
        let Some(Call::Open(v)) = before.last() else {
            panic!("the last call is not open: {before:?}");
        };
        assert_eq!(v.entries, Vec::new());
    }

    /// `close` of another generation than the open one does nothing.
    #[test]
    fn close_of_another_generation_does_nothing() {
        let (rec, vs) = view_state(3);
        vs.open(2);
        let before = rec.calls();
        vs.close(1);
        assert_eq!(rec.calls(), before);
    }

    /// `rev` is not reset between runs: one counter for the life of the ViewState.
    #[test]
    fn rev_continues_across_generations() {
        let (rec, vs) = view_state(3);
        vs.open(1);
        vs.close(1);
        vs.open(2);
        assert_eq!(rec.revs(), vec![1, 2]);
    }

    /// A change of the limit reaches the view at once (the board's lowered-limit rule through
    /// the view).
    #[test]
    fn lowering_the_limit_updates_the_view_with_fewer_lines() {
        let (rec, vs) = view_state(3);
        vs.open(1);
        for (seq, ms) in [(1, 3000), (2, 1000), (3, 2000)] {
            vs.phrase(1, PhraseEvent::Recognised(mic(seq, ms), format!("t{seq}")));
        }
        vs.set_limit(2);
        let Some(v) = rec.last_view() else {
            panic!("no view");
        };
        let texts: Vec<&str> = v
            .entries
            .iter()
            .filter_map(|e| match e {
                SubtitleEntry::Line { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, vec!["t2", "t3"]);
    }

    /// The wire of `SubtitleView` is the shape of contracts/ipc.md.
    #[test]
    fn the_view_serialises_to_the_ipc_shape() {
        let (rec, vs) = view_state(3);
        vs.open(1);
        vs.set_recording(false);
        vs.set_warnings(vec![IndicatorWarning::of(
            7,
            &CallWarning::LowDisk,
            UiLanguage::En,
        )]);
        vs.phrase(1, PhraseEvent::Recognised(mic(1, 1000), "hello".into()));
        vs.phrase(1, PhraseEvent::Failed(sys(2, 2500), PhraseFailure::Skipped));
        vs.phrase(1, PhraseEvent::Waiting(mic(3, 3000)));
        let Some(view) = rec.last_view() else {
            panic!("no view");
        };
        let actual = serde_json::to_value(&view).unwrap_or_default();
        let id = |i: usize| actual["entries"][i]["id"].clone();
        let expected = serde_json::json!({
            "rev": view.rev,
            "lang": "en",
            "entries": [
                { "kind": "line", "id": id(0), "track": "mic", "text": "hello" },
                {
                    "kind": "failed", "id": id(1), "track": "system", "count": 1,
                    "reason": PhraseFailure::Skipped.reason_text(UiLanguage::En)
                },
                { "kind": "waiting", "id": id(2), "track": "mic" }
            ],
            "recording": false,
            "warnings": [
                { "id": 7, "kind": "lowDisk", "text": text(UiLanguage::En, WARNING_LOW_DISK, &[]) }
            ],
            "style": { "fontPx": 18, "opacity": 80, "clickThrough": false }
        });
        assert_eq!(actual, expected);
        assert!(
            id(0).is_u64() && id(1).is_u64() && id(2).is_u64(),
            "{actual}"
        );
    }

    /// Stress leg: the worker-like and the session-like callers change the view at once;
    /// the display receives the revs 1..=1+N*M strictly in order, one more than the last.
    #[test]
    fn revs_reach_the_display_strictly_in_order_under_concurrent_changes() {
        const THREADS: u64 = 8;
        const CHANGES: u64 = 50;
        let (rec, vs) = view_state(4);
        let vs = Arc::new(vs);
        vs.open(1);
        let handles: Vec<_> = (0..THREADS)
            .map(|t| {
                let vs = vs.clone();
                std::thread::spawn(move || {
                    for i in 0..CHANGES {
                        if t % 2 == 0 {
                            // worker-like: phrase answers
                            let seq = t * CHANGES + i;
                            vs.phrase(1, PhraseEvent::Recognised(mic(seq, seq * 10), "x".into()));
                        } else {
                            // session-like: a style change, always a new value
                            vs.set_style(style(100 + (t * CHANGES + i) as u32));
                        }
                    }
                })
            })
            .collect();
        for h in handles {
            assert!(h.join().is_ok(), "a caller panicked");
        }
        let expected: Vec<u64> = (1..=1 + THREADS * CHANGES).collect();
        assert_eq!(rec.revs(), expected);
    }

    /// A display whose first `update` blocks until released, for the gated leg.
    struct GatedDisplay {
        first_update_seen: AtomicBool,
        entered: Mutex<mpsc::Sender<()>>,
        release: Mutex<mpsc::Receiver<()>>,
        revs: Mutex<Vec<u64>>,
    }

    impl SubtitleDisplay for GatedDisplay {
        fn open(&self, view: SubtitleView) {
            lock(&self.revs).push(view.rev);
        }
        fn update(&self, view: SubtitleView) {
            if !self.first_update_seen.swap(true, Ordering::SeqCst) {
                let _ = lock(&self.entered).send(());
                // bounded, so a wrong implementation cannot hang the run
                let _ = lock(&self.release).recv_timeout(Duration::from_secs(10));
            }
            lock(&self.revs).push(view.rev);
        }
        fn levels(&self, _tick: IndicatorTick) {}
        fn close(&self) {}
    }

    /// Bite leg: while one change's display call is in flight, a second change must not get
    /// past the view lock, so the display sees revs in order. A wrong implementation that
    /// takes the rev under the lock and calls the display after it records `[.., 3, 2]`.
    #[test]
    fn a_second_change_waits_while_the_first_display_call_is_in_flight() {
        gated_leg(|vs| vs.set_style(style(20)), |vs| vs.set_style(style(21)));
    }

    /// The same bite leg through the worker's path: `phrase` calls the display inside the
    /// guard too, and a session change waits behind it.
    #[test]
    fn a_session_change_waits_while_a_phrase_display_call_is_in_flight() {
        gated_leg(
            |vs| vs.phrase(1, PhraseEvent::Waiting(mic(1, 1000))),
            |vs| vs.set_style(style(21)),
        );
    }

    /// And the other way round: a phrase waits behind a session change's display call.
    #[test]
    fn a_phrase_waits_while_a_session_display_call_is_in_flight() {
        gated_leg(
            |vs| vs.set_style(style(20)),
            |vs| vs.phrase(1, PhraseEvent::Waiting(mic(1, 1000))),
        );
    }

    fn gated_leg(
        first_op: impl FnOnce(&ViewState) + Send + 'static,
        second_op: impl FnOnce(&ViewState) + Send + 'static,
    ) {
        let (entered_tx, entered_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let display = Arc::new(GatedDisplay {
            first_update_seen: AtomicBool::new(false),
            entered: Mutex::new(entered_tx),
            release: Mutex::new(release_rx),
            revs: Mutex::new(Vec::new()),
        });
        let vs = Arc::new(ViewState::new(
            display.clone(),
            UiLanguage::En,
            3,
            style(18),
        ));
        vs.open(1);

        let first = {
            let vs = vs.clone();
            std::thread::spawn(move || first_op(&vs))
        };
        let entered = entered_rx.recv_timeout(Duration::from_secs(10)).is_ok();

        let (done_tx, done_rx) = mpsc::channel::<()>();
        let second = {
            let vs = vs.clone();
            std::thread::spawn(move || {
                second_op(&vs);
                let _ = done_tx.send(());
            })
        };
        let second_returned_early = done_rx.recv_timeout(Duration::from_millis(300)).is_ok();

        let _ = release_tx.send(());
        assert!(
            first.join().is_ok() && second.join().is_ok(),
            "a caller panicked"
        );

        assert!(entered, "the first update never reached the display");
        assert!(
            !second_returned_early,
            "the second change returned while the first display call held the view"
        );
        assert_eq!(*lock(&display.revs), vec![1, 2, 3]);
    }
}
