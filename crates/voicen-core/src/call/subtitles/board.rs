//! The subtitle board and the view state (spec 008, data-model "Board", contracts
//! core-subtitles "Display port", contracts ipc `SubtitleView`; T-311).
//!
//! RED-TESTS SKELETON (T-311 red stage): the types below are signatures only; every body
//! is `todo!()`. The implement stage replaces the bodies and removes this note.
#![allow(dead_code, unused_variables)]

use std::sync::{Arc, Mutex};

use serde::Serialize;

use crate::call::capture::CaptureStamp;
use crate::call::events::{FailReason, Track};
use crate::call::indicator::{IndicatorTick, IndicatorWarning};
use crate::i18n::UiLanguage;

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
        todo!("T-311")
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

/// The pure rules of data-model "Board": no thread, no clock, no I/O.
#[derive(Debug)]
pub struct Board {
    limit: usize,
}

impl Board {
    pub fn new(limit: usize) -> Board {
        todo!("T-311")
    }

    /// The phrase is `Waiting` or `Sent`.
    pub fn waiting(&mut self, key: PhraseKey) {
        todo!("T-311")
    }

    /// The phrase has text.
    pub fn recognised(&mut self, key: PhraseKey, text: String) {
        todo!("T-311")
    }

    /// The phrase failed or was skipped.
    pub fn failed(&mut self, key: PhraseKey, failure: PhraseFailure) {
        todo!("T-311")
    }

    /// The phrase is `Empty` or `Discarded`: it leaves the waiting set and makes no entry.
    pub fn settled(&mut self, key: PhraseKey) {
        todo!("T-311")
    }

    pub fn set_limit(&mut self, limit: usize) {
        todo!("T-311")
    }

    pub fn clear(&mut self) {
        todo!("T-311")
    }

    /// The kept entries plus the waiting marks, sorted by (start, mic before system, seq).
    pub fn entries(&self) -> Vec<BoardEntry> {
        todo!("T-311")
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

/// The one owner of the view and the only caller of [`SubtitleDisplay`]: every change and
/// its display call happen in one critical section, so `rev` grows in call order.
pub struct ViewState {
    display: Arc<dyn SubtitleDisplay>,
    inner: Mutex<()>,
}

impl ViewState {
    pub fn new(
        display: Arc<dyn SubtitleDisplay>,
        lang: UiLanguage,
        limit: usize,
        style: SubtitleStyle,
    ) -> ViewState {
        todo!("T-311")
    }

    /// Starts generation `generation`: an empty board, `display.open` with the next rev.
    pub fn open(&self, generation: u64) {
        todo!("T-311")
    }

    /// Ends generation `generation`: the board is cleared and `display.close` is called.
    /// Another generation: nothing happens.
    pub fn close(&self, generation: u64) {
        todo!("T-311")
    }

    /// A phrase transition of `generation`; of any other generation: nothing happens.
    pub fn phrase(&self, generation: u64, event: PhraseEvent) {
        todo!("T-311")
    }

    pub fn set_recording(&self, recording: bool) {
        todo!("T-311")
    }

    pub fn set_warnings(&self, warnings: Vec<IndicatorWarning>) {
        todo!("T-311")
    }

    pub fn set_lang(&self, lang: UiLanguage) {
        todo!("T-311")
    }

    pub fn set_style(&self, style: SubtitleStyle) {
        todo!("T-311")
    }

    pub fn set_limit(&self, limit: usize) {
        todo!("T-311")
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
            std::thread::spawn(move || vs.set_style(style(20)))
        };
        let entered = entered_rx.recv_timeout(Duration::from_secs(10)).is_ok();

        let (done_tx, done_rx) = mpsc::channel::<()>();
        let second = {
            let vs = vs.clone();
            std::thread::spawn(move || {
                vs.set_style(style(21));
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
