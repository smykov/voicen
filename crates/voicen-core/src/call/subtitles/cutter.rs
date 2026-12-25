//! The phrase cutter (spec 008, contracts/core-subtitles.md "Phrase cutter"; T-306): one
//! track's live 16 kHz audio, delivered as stamped blocks, cut into phrases for the final
//! pass to transcribe.
//!
//! The rules, all on the capture clock (every time is a stamp; no thread, no clock of its
//! own):
//!
//! - [`PhraseCutter::audio`] advances in steps of [`STEP_MS`] whatever the blocks are like:
//!   one detection per step, over the last [`WINDOW_MS`] at most.
//! - A phrase opens at the first detected speech and ends at the first step at or past
//!   [`PHRASE_PAUSE_MS`] without speech, at [`PHRASE_MAX_MS`] after its first speech (the
//!   cut is exactly there and no padding crosses it), at a break ([`PhraseCutter::break_at`])
//!   and at a stamp jump of [`PHRASE_PAUSE_MS`] or more, which `audio` treats as a break.
//! - A closed phrase keeps [`PAD_MS`] of audio on each side, clamped at a break, a gap, the
//!   cut and the start of the window.
//! - Every block's samples are placed by that block's own stamp, so a few ms of jitter
//!   neither split a phrase nor add up; a hole under [`PHRASE_PAUSE_MS`] is time without
//!   speech on the clock.
//! - Speech before `speech_end + PHRASE_PAUSE_MS` of the last phrase closed at its pause,
//!   or before the last cut, is old: it never opens a second phrase while it stays in the
//!   window.
//! - Every detection goes through one function: after the detector's first error, or with no
//!   detector, the energy threshold answers for the rest of the cutter's life and the call
//!   that first used it reports `fell_back`, once.
//!
//! Memory: the history holds the last [`WINDOW_MS`], or while a phrase is open its audio,
//! from [`PAD_MS`] before its first speech to at most [`PHRASE_PAUSE_MS`] plus [`STEP_MS`]
//! past its last speech (a phrase is cut at [`PHRASE_MAX_MS`]).

use std::sync::Arc;

use crate::audio::{AudioBuffer, SAMPLE_RATE};
use crate::call::capture::CaptureStamp;
use crate::call::events::Track;
use crate::call::final_pass::PAD_MS;
use crate::vad::{EnergyDetector, SpeechSpan, SpeechSpans};

/// A phrase ends after this long without speech.
pub const PHRASE_PAUSE_MS: u64 = 600;
/// A phrase is cut at this length after its first speech.
pub const PHRASE_MAX_MS: u64 = 10_000;
/// One detection per this much audio.
pub const STEP_MS: u64 = 250;
/// Each detection sees the last this much audio at most.
pub const WINDOW_MS: u64 = 2_000;

/// Nanoseconds per sample at 16 kHz.
const NS_PER_SAMPLE: u64 = 1_000_000_000 / SAMPLE_RATE as u64;
const PAUSE_NS: u64 = PHRASE_PAUSE_MS * 1_000_000;
const MAX_NS: u64 = PHRASE_MAX_MS * 1_000_000;
const STEP_NS: u64 = STEP_MS * 1_000_000;
const WINDOW_NS: u64 = WINDOW_MS * 1_000_000;
/// The padding in samples.
const PAD_SAMPLES: usize = (PAD_MS as usize) * (SAMPLE_RATE as usize / 1_000);

/// One phrase of a track: the audio around its speech, with its first speech and the end
/// of its last on the capture clock.
#[derive(Debug, Clone, PartialEq)]
pub struct Phrase {
    pub track: Track,
    /// The stamp of the first speech of the phrase.
    pub start: CaptureStamp,
    /// The stamp after the last speech of the phrase.
    pub speech_end: CaptureStamp,
    /// The speech and up to [`PAD_MS`] on each side, clamped at a break, a gap, the cut
    /// and the start of the window.
    pub audio: AudioBuffer,
}

/// What one call closed, and whether its detection was the first to use the fallback.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CutOutput {
    pub phrases: Vec<Phrase>,
    /// True in exactly one output per cutter: the one whose detection first used the
    /// energy threshold.
    pub fell_back: bool,
}

/// A run of contiguous samples in the history: the stamp of its first sample.
#[derive(Debug, Clone, Copy)]
struct Run {
    offset: usize,
    stamp: u64,
}

/// The phrase being built.
#[derive(Debug, Clone, Copy)]
struct Open {
    /// The stamp of the first speech.
    start: u64,
    /// The stamp after the last speech seen so far.
    speech_end: u64,
    /// Where its audio begins in the history (the padding before `start`, once clamped).
    audio_from: usize,
}

/// The phrase cutter of one track. See the module docs.
pub struct PhraseCutter {
    track: Track,
    /// The primary detector; `None` means it could not be loaded (FR-008).
    spans: Option<Arc<dyn SpeechSpans>>,
    fallback: EnergyDetector,
    /// The latch: once the fallback answered, the primary is never asked again.
    fallen_back: bool,
    /// Set with the latch; the output of the call that holds that detection reports it.
    report_fallback: bool,
    /// The samples received, each run placed by its block's own stamp.
    samples: Vec<i16>,
    runs: Vec<Run>,
    /// Speech before this stamp belongs to a closed phrase (its `speech_end` plus the
    /// pause, or the cut). Zero when nothing was closed in this window.
    floor: u64,
    /// After a cut, the next phrase takes no padding before this stamp.
    cut: Option<u64>,
    open: Option<Open>,
    /// The stamp of the next step.
    next_step: u64,
    /// The stamp up to which the last detection looked.
    analysed: u64,
    /// The phrases closed since the last output.
    closed: Vec<Phrase>,
}

impl PhraseCutter {
    /// One track's cutter over a shared detector (`None` falls back at once) and the
    /// energy threshold every cutter owns.
    pub fn new(
        track: Track,
        spans: Option<Arc<dyn SpeechSpans>>,
        fallback: EnergyDetector,
    ) -> PhraseCutter {
        PhraseCutter {
            track,
            spans,
            fallback,
            fallen_back: false,
            report_fallback: false,
            samples: Vec::new(),
            runs: Vec::new(),
            floor: 0,
            cut: None,
            open: None,
            next_step: 0,
            analysed: 0,
            closed: Vec::new(),
        }
    }
}

/// The block as the buffers the detectors and the phrases are made of. At 16 kHz mono
/// `from_frames` cannot fail (one channel divides every length, nothing is resampled), so
/// its error arm is unreachable; an empty block keeps the code free of `unwrap` without a
/// second conversion rule.
fn block_buffer(samples: &[f32]) -> AudioBuffer {
    AudioBuffer::from_frames(samples, SAMPLE_RATE, 1)
        .unwrap_or_else(|_| AudioBuffer::from_16k_mono(Vec::new()))
}

/// The number of samples of a run stamped `stamp` that lie before `pos` (a run's samples
/// are `stamp + k * NS_PER_SAMPLE`); also the first sample at or after `pos`.
fn samples_before(stamp: u64, pos: u64) -> usize {
    usize::try_from(pos.saturating_sub(stamp).div_ceil(NS_PER_SAMPLE)).unwrap_or(usize::MAX)
}

impl PhraseCutter {
    /// The stamp after the last sample; zero with an empty history.
    fn end(&self) -> u64 {
        self.runs
            .last()
            .map(|r| r.stamp + self.run_len(self.runs.len() - 1) as u64 * NS_PER_SAMPLE)
            .unwrap_or(0)
    }

    /// The number of samples of run `i`: up to the next run's offset, or the end.
    fn run_len(&self, i: usize) -> usize {
        match self.runs.get(i + 1) {
            Some(next) => next.offset - self.runs[i].offset,
            None => self.samples.len() - self.runs[i].offset,
        }
    }

    /// Places a block as a new run at its own stamp, after the history's end: a block
    /// stamped a few ms before the previous end continues the timeline (the previous
    /// block's end over-estimates, its samples stay); one stamped a few ms late leaves a
    /// hole, which the clock counts as time without speech.
    fn push(&mut self, at: u64, samples: &[f32]) {
        let at = at.max(self.end());
        let block = block_buffer(samples);
        if block.samples().is_empty() {
            return;
        }
        self.runs.push(Run {
            offset: self.samples.len(),
            stamp: at,
        });
        self.samples.extend_from_slice(block.samples());
    }

    /// The history index of the first sample at or after the stamp `pos`: the sample
    /// itself when one has it, the first sample after a hole when `pos` falls in one.
    fn index_of(&self, pos: u64) -> usize {
        for (i, r) in self.runs.iter().enumerate() {
            let before = samples_before(r.stamp, pos);
            if before < self.run_len(i) {
                return r.offset + before;
            }
        }
        self.samples.len()
    }

    /// Forgets everything before the oldest audio still needed: the detection window's
    /// start, or the open phrase's audio when it reaches further back.
    fn trim(&mut self, pos: u64) {
        let keep = self
            .open
            .map_or(usize::MAX, |o| o.audio_from)
            .min(self.index_of(pos.saturating_sub(WINDOW_NS)));
        if keep == 0 {
            return;
        }
        let mut kept = Vec::with_capacity(self.runs.len());
        for (i, r) in self.runs.iter().enumerate() {
            if r.offset + self.run_len(i) <= keep {
                continue;
            }
            let into = keep.saturating_sub(r.offset);
            kept.push(Run {
                offset: r.offset.saturating_sub(keep),
                stamp: r.stamp + into as u64 * NS_PER_SAMPLE,
            });
        }
        self.runs = kept;
        self.samples.drain(..keep);
        if let Some(o) = &mut self.open {
            o.audio_from = o.audio_from.saturating_sub(keep);
        }
    }

    /// Feeds one block of 16 kHz mono audio whose first sample is stamped `at`, and
    /// returns every phrase the call closed. A stamp [`PHRASE_PAUSE_MS`] or more away
    /// from the last block's end ends the window before it like a break does.
    pub fn audio(&mut self, at: CaptureStamp, samples: &[f32]) -> CutOutput {
        let end = self.end();
        if !self.runs.is_empty() && at.ns().abs_diff(end) >= PAUSE_NS {
            // A jump of the stamps: the audio before it is a world of its own, as after
            // a break. It closes at its end, with the padding clamped there.
            self.finish(end);
        }
        if self.runs.is_empty() {
            // The steps are the clock's (every STEP_NS of it), not the block's: where a
            // block starts changes nothing about when the next detection runs.
            self.next_step = at.ns() / STEP_NS * STEP_NS + STEP_NS;
            self.analysed = at.ns();
        }
        self.push(at.ns(), samples);
        while self.end() >= self.next_step {
            let step = self.next_step;
            self.step(step);
            self.next_step = step.saturating_add(STEP_NS);
        }
        self.output()
    }

    /// The audio of the clock's `[from, to)` as one buffer: the history's samples at
    /// their stamps, holes as silence.
    fn window(&self, from: u64, to: u64) -> AudioBuffer {
        let len = samples_before(from, to);
        let mut out = vec![0i16; len];
        for (i, r) in self.runs.iter().enumerate() {
            let n = self.run_len(i);
            if r.stamp >= to || r.stamp + n as u64 * NS_PER_SAMPLE <= from {
                continue;
            }
            let skip = samples_before(r.stamp, from);
            let take = samples_before(r.stamp, to).min(n);
            let first = r.stamp + skip as u64 * NS_PER_SAMPLE;
            let dst = usize::try_from((first - from) / NS_PER_SAMPLE).unwrap_or(0);
            out[dst..dst + take - skip]
                .copy_from_slice(&self.samples[r.offset + skip..r.offset + take]);
        }
        AudioBuffer::from_16k_mono(out)
    }

    /// One detection over the clock's `[pos - WINDOW_MS, pos)`, its spans placed on the
    /// clock; closes what it closes and opens what it opens. The pause rule: a phrase ends
    /// at the first step at or past `speech_end + PHRASE_PAUSE_MS`.
    fn step(&mut self, pos: u64) {
        // The window starts where the audio does: no silence is invented before it.
        let from = pos
            .saturating_sub(WINDOW_NS)
            .max(self.runs.first().map_or(0, |r| r.stamp));
        let audio = self.window(from, pos);
        let spans = self.detect(&audio);
        for span in spans {
            // Old speech (before the floor) is the closed phrase's own: it never opens
            // another; the part of a span past the floor is new speech.
            let s = (from + span.start_ms * 1_000_000).max(self.floor);
            let e = from + span.end_ms * 1_000_000;
            if e <= self.floor {
                continue;
            }
            self.place(s, e);
        }
        if let Some(o) = self.open {
            if pos >= o.speech_end + PAUSE_NS {
                self.close_paused(o);
            }
        }
        self.analysed = pos;
        self.trim(pos);
    }

    /// The one detection path (the invariant): the primary's answer, or from its first
    /// error on (and with no primary at all) the energy threshold, latched for the rest of
    /// the cutter's life and reported in the output of the call that first used it. An
    /// error of the energy threshold keeps the whole window as speech, as the final pass
    /// does: never silence, never a drop.
    fn detect(&mut self, audio: &AudioBuffer) -> Vec<SpeechSpan> {
        if !self.fallen_back {
            if let Some(spans) = self.spans.as_ref().and_then(|p| p.speech_spans(audio).ok()) {
                return spans;
            }
            self.fallen_back = true;
            self.report_fallback = true;
        }
        self.fallback.speech_spans(audio).unwrap_or_else(|_| {
            vec![SpeechSpan {
                start_ms: 0,
                end_ms: (audio.samples().len() as u64) * 1_000 / u64::from(SAMPLE_RATE),
            }]
        })
    }

    /// The output of one call: what it closed, and the fallback report of its detection.
    fn output(&mut self) -> CutOutput {
        CutOutput {
            phrases: std::mem::take(&mut self.closed),
            fell_back: std::mem::take(&mut self.report_fallback),
        }
    }

    /// Puts one span of speech at `[s, e)` on the clock: it extends the open phrase, or
    /// ends that phrase at its pause and opens the next; speech reaching [`PHRASE_MAX_MS`]
    /// after the phrase's first speech cuts it exactly there.
    fn place(&mut self, s: u64, e: u64) {
        if let Some(o) = self.open {
            if s >= o.speech_end + PAUSE_NS {
                self.close_paused(o);
            } else {
                let cut = o.start + MAX_NS;
                if e >= cut {
                    // The cut: no padding after it, and the next phrase starts there with
                    // none before it.
                    self.close(o, cut, false);
                    self.floor = cut;
                    self.cut = Some(cut);
                    if e > cut {
                        self.open_new(cut, e, true);
                    }
                    return;
                }
                self.open = Some(Open {
                    speech_end: o.speech_end.max(e),
                    ..o
                });
                return;
            }
        }
        self.open_new(s, e, false);
    }

    /// Opens the phrase whose speech is `[s, e)`: its audio runs from [`PAD_MS`] before
    /// `s`, except at a cut (the cut itself) and not before an earlier cut.
    fn open_new(&mut self, s: u64, e: u64, at_cut: bool) {
        let index = self.index_of(s);
        let audio_from = if at_cut {
            index
        } else {
            index
                .saturating_sub(PAD_SAMPLES)
                .max(self.cut.map_or(0, |c| self.index_of(c)))
        };
        self.open = Some(Open {
            start: s,
            speech_end: e,
            audio_from,
        });
    }

    /// Closes the open phrase at its pause: padding on both sides, and from now on speech
    /// before `speech_end + PHRASE_PAUSE_MS` is this phrase's own, never another's.
    fn close_paused(&mut self, o: Open) {
        self.close(o, o.speech_end, true);
        self.floor = o.speech_end + PAUSE_NS;
        self.cut = None;
    }

    /// Closes the open phrase at `speech_end`: its audio from where it was opened to
    /// [`PAD_MS`] after the speech (the end of the history clamping it), or to the
    /// speech's end only at a cut (`pad_after` false). A phrase without speech is not a
    /// phrase.
    fn close(&mut self, o: Open, speech_end: u64, pad_after: bool) {
        let pad = if pad_after { PAD_SAMPLES } else { 0 };
        let audio_to = (self.index_of(speech_end) + pad).min(self.samples.len());
        let audio_from = o.audio_from.min(audio_to);
        if speech_end > o.start {
            self.closed.push(Phrase {
                track: self.track,
                start: CaptureStamp(o.start),
                speech_end: CaptureStamp(speech_end),
                audio: AudioBuffer::from_16k_mono(self.samples[audio_from..audio_to].to_vec()),
            });
        }
        self.open = None;
    }

    /// Ends the window at `pos`, the end of the last block, as a break does and as a
    /// stamp jump does: the unanalysed tail (less than one step) gets its detection, so
    /// the last speech is kept and a phrase can close at its pause inside it; every open
    /// phrase then closes, its padding after the speech reaching to the break at most
    /// (the end of the history clamps it); nothing of this side survives into the next.
    fn finish(&mut self, pos: u64) {
        if self.end() > self.analysed {
            self.step(pos);
        }
        if let Some(o) = self.open {
            self.close(o, o.speech_end, true);
        }
        self.samples.clear();
        self.runs.clear();
        self.open = None;
        self.floor = 0;
        self.cut = None;
        self.next_step = 0;
        self.analysed = 0;
    }

    /// Ends the window at `at`, the end of the last block, as the feed stamps a `Break`:
    /// the audio of the two sides of a break are never one phrase. A break with nothing
    /// open and nothing unanalysed changes nothing.
    pub fn break_at(&mut self, at: CaptureStamp) -> CutOutput {
        self.finish(at.ns());
        self.output()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, MutexGuard};

    use crate::audio::AudioBuffer;
    use crate::call::capture::CaptureStamp;
    use crate::call::events::Track;
    use crate::call::final_pass::PAD_MS;
    use crate::vad::{EnergyDetector, SpeechSpan, SpeechSpans, VadError};

    use super::{
        CutOutput, Phrase, PhraseCutter, PHRASE_MAX_MS, PHRASE_PAUSE_MS, STEP_MS, WINDOW_MS,
    };

    // ---- the tape: one track's audio, read back from its marks ---------------------------

    /// Samples per millisecond at 16 kHz.
    const SPM: usize = 16;
    /// The stamp of the track's first sample (ms): not zero, so that a cutter that takes a
    /// stamp for a position inside the audio is caught.
    const BASE_MS: u64 = 10_000;
    /// The amplitude of every sample of a speech ms: full scale, 0 dBFS.
    const LOUD: i16 = i16::MAX;
    /// The amplitude of every sample of a silence ms. Its sign carries one bit of the ms's
    /// position on the tape. The same for every ms, and about -36 dBFS a frame, so that
    /// the energy detector hears speech in a speech ms only.
    const MARK: i16 = 512;

    fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
        m.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// An `f32` that `AudioBuffer::from_frames` turns into `k`.
    fn unit(k: i16) -> f32 {
        f32::from(k) / f32::from(i16::MAX)
    }

    /// One track's audio a millisecond at a time: every ms is speech or silence, and its
    /// 16 samples carry its position on the tape (bit `i` of the position in the sign of
    /// sample `i`) and its speech flag (their amplitude), so that the audio of a phrase
    /// reads back to the ms it came from. The position fits 16 bits: a tape is at most
    /// 65 536 ms.
    struct Tape {
        speech: Vec<bool>,
    }

    impl Tape {
        /// `total_ms` of audio, speech on the half-open `intervals` (tape ms).
        fn new(total_ms: u64, intervals: &[(u64, u64)]) -> Tape {
            assert!(total_ms <= 1 << SPM, "the position mark has 16 bits");
            let mut speech = vec![false; usize::try_from(total_ms).unwrap_or(0)];
            for &(from, to) in intervals {
                for ms in from..to {
                    if let Some(s) = usize::try_from(ms).ok().and_then(|i| speech.get_mut(i)) {
                        *s = true;
                    }
                }
            }
            Tape { speech }
        }

        fn total(&self) -> u64 {
            u64::try_from(self.speech.len()).unwrap_or(0)
        }

        fn is_speech(&self, ms: u64) -> bool {
            usize::try_from(ms)
                .ok()
                .and_then(|i| self.speech.get(i))
                .copied()
                .unwrap_or(false)
        }

        /// The samples of `[from, to)` in tape ms.
        fn block(&self, from: u64, to: u64) -> Vec<f32> {
            let mut out = Vec::new();
            for ms in from..to {
                let level = if self.is_speech(ms) { LOUD } else { MARK };
                for bit in 0..SPM {
                    let negative = (ms >> bit) & 1 == 1;
                    out.push(unit(if negative { -level } else { level }));
                }
            }
            out
        }
    }

    /// Every ms of `audio` with its position on the tape and its speech flag; panics when
    /// the audio is not whole milliseconds.
    fn millis(audio: &AudioBuffer) -> Vec<(u64, bool)> {
        let samples = audio.samples();
        assert!(
            samples.len().is_multiple_of(SPM),
            "audio is not whole milliseconds"
        );
        samples
            .as_chunks::<SPM>()
            .0
            .iter()
            .map(|ms| {
                let position = ms
                    .iter()
                    .enumerate()
                    .fold(0u64, |p, (bit, v)| p | (u64::from(*v < 0) << bit));
                let speech = ms
                    .first()
                    .map(|v| v.unsigned_abs() > LOUD.unsigned_abs() / 2)
                    .unwrap_or(false);
                (position, speech)
            })
            .collect()
    }

    /// Where `audio` lies on the tape: its first ms and the ms after its last; panics when
    /// its ms do not follow each other (a hole or a repeat: both sides of a break or of a
    /// gap in one phrase are caught here).
    fn range(audio: &AudioBuffer) -> (u64, u64) {
        let millis = millis(audio);
        let first = millis.first().map(|&(m, _)| m).unwrap_or(0);
        for (i, &(m, _)) in millis.iter().enumerate() {
            assert_eq!(
                m,
                first + u64::try_from(i).unwrap_or(0),
                "the audio is not contiguous at its ms {i}"
            );
        }
        (first, first + u64::try_from(millis.len()).unwrap_or(0))
    }

    // ---- the fake detector -----------------------------------------------------------------

    #[derive(Default)]
    struct FakeState {
        /// Every call: the first tape ms of the window and its length in ms.
        calls: Vec<(u64, u64)>,
        /// The 1-based number of the one call that fails.
        fail_at: Option<usize>,
    }

    /// The primary detector: speech is read from the marks of the samples it is given,
    /// never from a script, so a wrong window or a wrong offset shows in the phrases.
    /// Every call is recorded; exactly the `fail_at`-th call (1-based) fails with `Failed`
    /// and the calls after it answer again, so a cutter that keeps asking after its
    /// fallback is caught by the count. Clones share one state, so two cutters can share
    /// one detector, as the worker's two tracks will.
    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<FakeState>>);

    impl Fake {
        fn failing(fail_at: usize) -> Fake {
            Fake(Arc::new(Mutex::new(FakeState {
                calls: Vec::new(),
                fail_at: Some(fail_at),
            })))
        }

        fn calls(&self) -> Vec<(u64, u64)> {
            lock(&self.0).calls.clone()
        }
    }

    impl SpeechSpans for Fake {
        fn name(&self) -> &'static str {
            "fake"
        }

        fn speech_spans(&self, audio: &AudioBuffer) -> Result<Vec<SpeechSpan>, VadError> {
            let millis = millis(audio);
            let len = u64::try_from(millis.len()).unwrap_or(0);
            let mut state = lock(&self.0);
            state
                .calls
                .push((millis.first().map(|&(m, _)| m).unwrap_or(0), len));
            if state.fail_at == Some(state.calls.len()) {
                return Err(VadError::Failed);
            }
            let mut spans = Vec::new();
            let mut open: Option<u64> = None;
            for (i, &(_, speech)) in millis.iter().enumerate() {
                let i = u64::try_from(i).unwrap_or(0);
                if speech {
                    if open.is_none() {
                        open = Some(i);
                    }
                } else if let Some(a) = open.take() {
                    spans.push(SpeechSpan {
                        start_ms: a,
                        end_ms: i,
                    });
                }
            }
            if let Some(a) = open {
                spans.push(SpeechSpan {
                    start_ms: a,
                    end_ms: len,
                });
            }
            Ok(spans)
        }
    }

    // ---- driving one cutter over a tape ----------------------------------------------------

    /// One cutter over one tape. Every call's output is kept, with the tape ms the call
    /// ended at (the block's end, or `break_at`'s stamp).
    struct Run {
        track: Track,
        tape: Tape,
        cutter: PhraseCutter,
        /// The tape ms delivered so far.
        cursor: u64,
        /// The stamp (tape ms) where the last block ended.
        end: u64,
        /// Every output in call order.
        outputs: Vec<(u64, CutOutput)>,
    }

    impl Run {
        fn new(track: Track, tape: Tape, spans: Option<Arc<dyn SpeechSpans>>) -> Run {
            Run {
                track,
                tape,
                cutter: PhraseCutter::new(track, spans, EnergyDetector::new()),
                cursor: 0,
                end: 0,
                outputs: Vec::new(),
            }
        }

        fn with_fake(track: Track, tape: Tape, fake: &Fake) -> Run {
            let spans: Arc<dyn SpeechSpans> = Arc::new(fake.clone());
            Run::new(track, tape, Some(spans))
        }

        /// One block: the tape's `[from, to)` stamped `at` (tape ms).
        fn push(&mut self, from: u64, to: u64, at: u64) {
            let samples = self.tape.block(from, to);
            let out = self
                .cutter
                .audio(CaptureStamp::from_ms(BASE_MS + at), &samples);
            self.cursor = to;
            self.end = at + (to - from);
            self.outputs.push((self.end, out));
        }

        /// The tape up to `to` in blocks of `block_ms` with continuous stamps.
        fn feed_to(&mut self, to: u64, block_ms: u64) {
            while self.cursor < to {
                let from = self.cursor;
                self.push(from, (from + block_ms).min(to), self.end);
            }
        }

        /// The rest of the tape in blocks of `block_ms` with continuous stamps.
        fn feed(&mut self, block_ms: u64) {
            let total = self.tape.total();
            self.feed_to(total, block_ms);
        }

        /// `break_at` with the end of the last block, as the feed stamps it.
        fn brk(&mut self) {
            let out = self
                .cutter
                .break_at(CaptureStamp::from_ms(BASE_MS + self.end));
            self.outputs.push((self.end, out));
        }

        /// The output of the last call.
        fn last(&self) -> &CutOutput {
            self.outputs
                .iter()
                .next_back()
                .map(|(_, o)| o)
                .unwrap_or_else(|| panic!("no call yet"))
        }

        /// Every phrase of every output, in order.
        fn phrases(&self) -> Vec<Phrase> {
            self.outputs
                .iter()
                .flat_map(|(_, o)| o.phrases.iter())
                .cloned()
                .collect()
        }

        /// The ms of every call that reported the fallback.
        fn fallbacks(&self) -> Vec<u64> {
            self.outputs
                .iter()
                .filter(|(_, o)| o.fell_back)
                .map(|&(ms, _)| ms)
                .collect()
        }

        /// True while every output holds no phrase and reports no fallback.
        fn quiet(&self) -> bool {
            self.outputs
                .iter()
                .all(|(_, o)| o.phrases.is_empty() && !o.fell_back)
        }
    }

    // ---- what a test expects ---------------------------------------------------------------

    /// One phrase as a test expects it, in ms relative to the tape's zero: `start` and
    /// `speech_end` on the capture clock (where a gap makes the clock jump, they differ
    /// from the tape), then the first ms of its audio on the tape and the ms after its last.
    type Want = (u64, u64, u64, u64);

    fn check(track: Track, phrases: &[Phrase], want: &[Want]) {
        assert_eq!(phrases.len(), want.len(), "phrases: {phrases:?}");
        for (p, &(start, speech_end, audio_from, audio_to)) in phrases.iter().zip(want) {
            assert_eq!(p.track, track, "track of {p:?}");
            assert_eq!(
                p.start,
                CaptureStamp::from_ms(BASE_MS + start),
                "start of {p:?}"
            );
            assert_eq!(
                p.speech_end,
                CaptureStamp::from_ms(BASE_MS + speech_end),
                "speech_end of {p:?}"
            );
            assert_eq!(range(&p.audio), (audio_from, audio_to), "audio of {p:?}");
        }
    }

    /// The last call's output holds exactly `want`.
    fn output(run: &Run, want: &[Want]) {
        check(run.track, &run.last().phrases, want);
    }

    /// A phrase found by the energy detector, whose spans end on 30 ms frame edges of
    /// its window: `start` inside `start`, `speech_end` inside `speech_end` (tape ms),
    /// and audio that covers `[covers.0, covers.1)` of the tape.
    fn energy(p: &Phrase, start: (u64, u64), speech_end: (u64, u64), covers: (u64, u64)) {
        let s = p.start.ns() / 1_000_000;
        let e = p.speech_end.ns() / 1_000_000;
        assert!(
            (BASE_MS + start.0..=BASE_MS + start.1).contains(&s),
            "start {s} of {p:?}"
        );
        assert!(
            (BASE_MS + speech_end.0..=BASE_MS + speech_end.1).contains(&e),
            "speech_end {e} of {p:?}"
        );
        let (audio_from, audio_to) = range(&p.audio);
        assert!(
            audio_from <= covers.0 && audio_to >= covers.1,
            "audio {audio_from}..{audio_to} of {p:?}"
        );
    }

    /// `run` holds exactly one phrase, found by the energy detector (see [`energy`]).
    fn one_energy_phrase(run: &Run, start: (u64, u64), speech_end: (u64, u64), covers: (u64, u64)) {
        let phrases = run.phrases();
        let [p] = phrases.as_slice() else {
            panic!("expected exactly one phrase, got {phrases:?}");
        };
        assert_eq!(p.track, run.track);
        energy(p, start, speech_end, covers);
    }

    // ---- the constants ---------------------------------------------------------------------

    /// Acceptance 4: the constants are the contract's, and the padding is the final pass's.
    #[test]
    fn the_constants_are_the_contracts() {
        assert_eq!(
            (PHRASE_PAUSE_MS, PHRASE_MAX_MS, STEP_MS, WINDOW_MS),
            (600, 10_000, 250, 2_000)
        );
        assert_eq!(PAD_MS, 200);
    }

    // ---- Acceptance 1: a phrase ends at 600 ms without speech --------------------------------

    /// Pause: nothing while the pause is under 600 ms, one phrase at the first step at or
    /// past it, with 200 ms of padding on each side.
    /// Bite: a lower limit, a phrase before the pause, padding missing.
    #[test]
    fn a_pause_of_600_ms_ends_the_phrase_at_the_first_step_past_it_with_padding_each_side() {
        let tape = Tape::new(4000, &[(1000, 2000)]);
        let mut run = Run::with_fake(Track::Mic, tape, &Fake::default());
        // Speech ends at 2000; the first step at or past 2600 is the one at 2750.
        run.feed_to(2700, 100);
        assert!(
            run.quiet(),
            "a phrase before the pause has 600 ms: {:?}",
            run.phrases()
        );
        run.feed_to(2800, 100);
        output(&run, &[(1000, 2000, 1000 - PAD_MS, 2000 + PAD_MS)]);
        run.feed(100);
        check(
            Track::Mic,
            &run.phrases(),
            &[(1000, 2000, 1000 - PAD_MS, 2000 + PAD_MS)],
        );
    }

    /// The pause is 600 ms exactly, on the capture clock: speech to 2150 is ended by the
    /// step at 2750, speech to 2151 is not (599 ms at that step).
    #[test]
    fn the_pause_is_600_ms_exactly() {
        let tape = Tape::new(3500, &[(1000, 2151)]);
        let mut run = Run::with_fake(Track::System, tape, &Fake::default());
        run.feed_to(2750, 250);
        assert!(run.quiet(), "599 ms ended the phrase: {:?}", run.phrases());
        run.feed(250);
        check(
            Track::System,
            &run.phrases(),
            &[(1000, 2151, 1000 - PAD_MS, 2151 + PAD_MS)],
        );

        let tape = Tape::new(3500, &[(1000, 2150)]);
        let mut run = Run::with_fake(Track::System, tape, &Fake::default());
        run.feed_to(2750, 250);
        output(&run, &[(1000, 2150, 1000 - PAD_MS, 2150 + PAD_MS)]);
    }

    /// A phrase ends at a pause of 600 ms even when new speech follows at once: at the
    /// step at 2750 the first phrase closes (its pause began at 2000) and the speech from
    /// 2650 opens the second; they are never one longer phrase.
    #[test]
    fn new_speech_after_a_pause_of_600_ms_opens_a_second_phrase_not_a_longer_first_one() {
        let tape = Tape::new(5000, &[(1000, 2000), (2650, 3400)]);
        let mut run = Run::with_fake(Track::Mic, tape, &Fake::default());
        run.feed_to(2750, 250);
        output(&run, &[(1000, 2000, 1000 - PAD_MS, 2000 + PAD_MS)]);
        run.feed(250);
        check(
            Track::Mic,
            &run.phrases(),
            &[
                (1000, 2000, 1000 - PAD_MS, 2000 + PAD_MS),
                (2650, 3400, 2650 - PAD_MS, 3400 + PAD_MS),
            ],
        );
    }

    /// 10 s: 25 s of speech is cut at 10 s and at 20 s, exactly there, with no padding
    /// across a cut; the three phrases together hold every sample once.
    /// Bite: a cut that waits for the next step, padding across a cut, a sample lost.
    #[test]
    fn ten_seconds_of_speech_are_cut_at_ten_and_twenty_seconds_with_no_sample_lost_or_repeated() {
        let tape = Tape::new(26_000, &[(0, 25_000)]);
        let mut run = Run::with_fake(Track::Mic, tape, &Fake::default());
        run.feed(3000);
        let want = [
            (0, 10_000, 0, 10_000),
            (10_000, 20_000, 10_000, 20_000),
            (20_000, 25_000, 20_000, 25_000 + PAD_MS),
        ];
        check(Track::Mic, &run.phrases(), &want);
        let mut at = 0;
        for p in run.phrases() {
            let (a, b) = range(&p.audio);
            assert_eq!(a, at, "a sample lost or repeated at {a}");
            at = b;
        }
        assert_eq!(at, 25_000 + PAD_MS);
    }

    /// The 10 s run from the first speech, not on the track's clock, and the cut is
    /// exactly 10 s later, not at the next step: speech from 100 ms is cut at 10 100 and
    /// at 20 100, the next phrase starting at each cut.
    #[test]
    fn the_ten_second_cut_is_ten_seconds_after_the_first_speech_not_at_the_next_step() {
        let tape = Tape::new(26_200, &[(100, 25_100)]);
        let mut run = Run::with_fake(Track::System, tape, &Fake::default());
        run.feed(250);
        check(
            Track::System,
            &run.phrases(),
            &[
                (100, 10_100, 0, 10_100),
                (10_100, 20_100, 10_100, 20_100),
                (20_100, 25_100, 20_100, 25_100 + PAD_MS),
            ],
        );
    }

    /// Gap: a jump of 600 ms in `at` ends the phrase like a break does: the unanalysed
    /// tail is analysed (the speech_end reaches the gap), the padding is clamped there,
    /// and the audio after the gap opens a phrase at its own stamp.
    /// Bite: no gap detection, the tail dropped, padding across the gap.
    #[test]
    fn a_stamp_gap_of_600_ms_ends_the_phrase_like_a_break() {
        // Speech runs on the tape from 1000 to 3100; the tape's 2100..3100 is stamped 2700..3700.
        let tape = Tape::new(5000, &[(1000, 3100)]);
        let mut run = Run::with_fake(Track::System, tape, &Fake::default());
        run.feed_to(2100, 250);
        assert!(run.quiet(), "{:?}", run.phrases());
        run.push(2100, 3100, 2700);
        output(&run, &[(1000, 2100, 1000 - PAD_MS, 2100)]);
        run.feed(250);
        check(
            Track::System,
            &run.phrases(),
            &[(1000, 2100, 1000 - PAD_MS, 2100), (2700, 3700, 2100, 3300)],
        );
    }

    /// A hole of 599 ms in the stamps is time without speech, not a break: speech on
    /// both sides of it stays inside one phrase (the hole is inside its audio's time).
    #[test]
    fn a_stamp_gap_of_599_ms_stays_inside_one_phrase() {
        let tape = Tape::new(5000, &[(1000, 3100)]);
        let mut run = Run::with_fake(Track::Mic, tape, &Fake::default());
        run.feed_to(2100, 250);
        run.push(2100, 3100, 2699);
        assert!(run.quiet(), "{:?}", run.phrases());
        run.feed(250);
        check(
            Track::Mic,
            &run.phrases(),
            &[(1000, 3699, 1000 - PAD_MS, 3300)],
        );
    }

    /// A hole under 600 ms is time without speech on the capture clock: the speech ends
    /// at 2000, the next block comes 599 ms late and is silence, and the phrase closes at
    /// the first step after 2600 on the clock (content 2250, stamped 2849), not 600 ms
    /// later in content. The phrase itself is the same as without the hole.
    #[test]
    fn a_hole_under_600_ms_counts_as_time_without_speech_on_the_clock() {
        let tape = Tape::new(4000, &[(1000, 2000)]);
        let mut run = Run::with_fake(Track::Mic, tape, &Fake::default());
        run.feed_to(2100, 250);
        run.push(2100, 2350, 2699);
        output(&run, &[(1000, 2000, 1000 - PAD_MS, 2000 + PAD_MS)]);
        run.feed(250);
        check(
            Track::Mic,
            &run.phrases(),
            &[(1000, 2000, 1000 - PAD_MS, 2000 + PAD_MS)],
        );
    }

    /// A few ms between a block's end and the next block's stamp are normal (the
    /// resampler holds samples back): they are neither gaps nor do they add up over a
    /// long call; every block's samples are placed by its own stamp.
    #[test]
    fn a_few_ms_of_stamp_jitter_neither_splits_a_phrase_nor_adds_up() {
        let tape = Tape::new(4000, &[(1000, 2000)]);
        let mut run = Run::with_fake(Track::Mic, tape, &Fake::default());
        // After an even block the next is stamped 7 ms late, after an odd one 2 ms early:
        // the tape's 1000 opens the block stamped 1010 (the block before ends at 1012), and
        // its 2000, the first silent ms, opens the block stamped 2020 (the block before
        // ends at 2022). Within 2 ms of either is the block's own clock; the first block's
        // clock would say 1000 and 2000, 10 and 20 ms off.
        let mut shift = 0i64;
        for i in 0..16u64 {
            let from = i * 250;
            let at = u64::try_from(i64::try_from(from).unwrap_or(0) + shift).unwrap_or(0);
            run.push(from, from + 250, at);
            shift += if i % 2 == 0 { 7 } else { -2 };
        }
        let phrases = run.phrases();
        let [p] = phrases.as_slice() else {
            panic!("expected one phrase, got {phrases:?}");
        };
        let start = p.start.ns() / 1_000_000;
        let end = p.speech_end.ns() / 1_000_000;
        assert!(
            (BASE_MS + 1010..=BASE_MS + 1012).contains(&start),
            "start {start} of {p:?}"
        );
        assert!(
            (BASE_MS + 2020..=BASE_MS + 2022).contains(&end),
            "speech_end {end} of {p:?}"
        );
        let (a, b) = range(&p.audio);
        assert!(
            (795..=805).contains(&a) && (2195..=2205).contains(&b),
            "audio {a}..{b} of {p:?}"
        );
    }

    /// Block split (the invariant): the same audio in 10 ms, 250 ms and 3 s blocks gives
    /// the same phrases, and the detector the same windows.
    /// Bite: steps that follow the blocks.
    #[test]
    fn the_same_audio_in_10_250_and_3000_ms_blocks_gives_the_same_phrases() {
        let cut = |block_ms: u64| {
            let tape = Tape::new(8000, &[(700, 1500), (2200, 2900), (3600, 7000)]);
            let fake = Fake::default();
            let mut run = Run::with_fake(Track::Mic, tape, &fake);
            run.feed_to(6000, block_ms);
            run.brk();
            run.feed(block_ms);
            (run.phrases(), fake.calls())
        };
        let (ten, ten_calls) = cut(10);
        let (quarter, quarter_calls) = cut(250);
        let (three, three_calls) = cut(3000);
        assert_eq!(ten, quarter);
        assert_eq!(ten, three);
        assert_eq!(ten_calls, quarter_calls);
        assert_eq!(ten_calls, three_calls);
        check(
            Track::Mic,
            &ten,
            &[
                (700, 1500, 700 - PAD_MS, 1500 + PAD_MS),
                (2200, 2900, 2200 - PAD_MS, 2900 + PAD_MS),
                (3600, 6000, 3600 - PAD_MS, 6000),
                (6000, 7000, 6000, 7000 + PAD_MS),
            ],
        );
    }

    /// The detection step of T-303 (Acceptance 4): one detection per 250 ms of audio,
    /// each over the last 2 s at most, whatever the blocks are like.
    #[test]
    fn detection_runs_every_250_ms_of_audio_over_the_last_2000_ms_whatever_the_blocks() {
        let windows = |block_ms: u64| {
            let tape = Tape::new(10_000, &[(0, 10_000)]);
            let fake = Fake::default();
            let mut run = Run::with_fake(Track::Mic, tape, &fake);
            run.feed(block_ms);
            check(Track::Mic, &run.phrases(), &[(0, 10_000, 0, 10_000)]);
            fake.calls()
        };
        let want: Vec<(u64, u64)> = (1..=40u64)
            .map(|i| {
                let step = i * 250;
                let from = step.saturating_sub(2_000);
                (from, step - from)
            })
            .collect();
        assert_eq!(windows(10_000), want);
        assert_eq!(windows(250), want);
        assert_eq!(windows(10), want);
    }

    // ---- Acceptance 2: both sides of a break stay apart; silence gives no phrase ----------

    /// Break: speech, a break, speech give two phrases, each made of its own side's
    /// samples only; a second break with nothing open changes nothing.
    /// Bite: the buffer surviving the break, one phrase across it.
    #[test]
    fn a_break_ends_the_phrase_and_the_audio_of_both_sides_stays_apart() {
        let tape = Tape::new(4000, &[(1000, 2000), (2400, 3400)]);
        let mut run = Run::with_fake(Track::Mic, tape, &Fake::default());
        run.feed_to(2400, 250);
        assert!(run.quiet(), "{:?}", run.phrases());
        run.brk();
        output(&run, &[(1000, 2000, 1000 - PAD_MS, 2000 + PAD_MS)]);
        run.brk();
        output(&run, &[]);
        run.feed(250);
        let phrases = run.phrases();
        check(
            Track::Mic,
            &phrases,
            &[
                (1000, 2000, 1000 - PAD_MS, 2000 + PAD_MS),
                (2400, 3400, 2400, 3400 + PAD_MS),
            ],
        );
        for p in &phrases {
            let (a, b) = range(&p.audio);
            assert!(b <= 2400 || a >= 2400, "a phrase spans the break: {p:?}");
        }
    }

    /// Up to 250 ms of audio since the last step is not analysed when a break comes: the
    /// break analyses it, so the speech_end reaches the break (the phrase keeps its last
    /// 250 ms of speech) and the padding is clamped there.
    /// Bite: `break_at` without its own detection.
    #[test]
    fn a_break_analyses_the_unanalysed_tail_so_the_last_250_ms_of_speech_are_kept() {
        let tape = Tape::new(2400, &[(1000, 2400)]);
        let mut run = Run::with_fake(Track::Mic, tape, &Fake::default());
        run.feed(250);
        assert!(run.quiet(), "{:?}", run.phrases());
        run.brk();
        output(&run, &[(1000, 2400, 1000 - PAD_MS, 2400)]);
    }

    /// Speech that starts only inside that tail still gives its phrase.
    #[test]
    fn speech_that_starts_only_in_the_tail_before_a_break_still_gives_a_phrase() {
        let tape = Tape::new(2400, &[(2300, 2400)]);
        let mut run = Run::with_fake(Track::Mic, tape, &Fake::default());
        run.feed(250);
        assert!(run.quiet(), "{:?}", run.phrases());
        run.brk();
        output(&run, &[(2300, 2400, 2300 - PAD_MS, 2400)]);
    }

    /// The break's own detection can close two phrases: the open one reaches its pause
    /// inside the tail (1300 + 600 = 1900) and new speech starts there.
    #[test]
    fn a_break_can_close_two_phrases_the_open_one_and_new_speech_in_its_tail() {
        let tape = Tape::new(1950, &[(1000, 1300), (1900, 1950)]);
        let mut run = Run::with_fake(Track::System, tape, &Fake::default());
        run.feed(250);
        assert!(run.quiet(), "{:?}", run.phrases());
        run.brk();
        output(
            &run,
            &[
                (1000, 1300, 1000 - PAD_MS, 1300 + PAD_MS),
                (1900, 1950, 1900 - PAD_MS, 1950),
            ],
        );
    }

    /// Silence gives no phrase, with breaks and with a gap; speech afterwards is cut as
    /// usual.
    /// Bite: an empty phrase at a break.
    #[test]
    fn silence_gives_no_phrase_with_breaks_and_gaps() {
        let tape = Tape::new(7000, &[(5000, 6000)]);
        let mut run = Run::with_fake(Track::System, tape, &Fake::default());
        run.feed_to(2400, 250);
        run.brk();
        run.brk();
        // A 700 ms gap: the tape's 2400..3400 is stamped 3100..4100, so the speech at the
        // tape's 5000..6000 is stamped 5700..6700.
        run.push(2400, 3400, 3100);
        run.feed_to(4500, 250);
        assert!(run.quiet(), "silence gave {:?}", run.phrases());
        run.feed(250);
        check(
            Track::System,
            &run.phrases(),
            &[(5700, 6700, 5000 - PAD_MS, 6000 + PAD_MS)],
        );
    }

    /// The speech of a closed phrase stays inside the 2 s window for a few steps and
    /// must not open a second phrase: one phrase, then silence, is one phrase in total.
    /// Bite: the 600 ms floor missing.
    #[test]
    fn old_speech_still_inside_the_window_does_not_open_a_second_phrase() {
        let tape = Tape::new(6000, &[(1000, 2000)]);
        let mut run = Run::with_fake(Track::Mic, tape, &Fake::default());
        run.feed_to(2750, 250);
        let closed_in = run.outputs.len();
        check(
            Track::Mic,
            &run.phrases(),
            &[(1000, 2000, 1000 - PAD_MS, 2000 + PAD_MS)],
        );
        run.feed(250);
        check(
            Track::Mic,
            &run.phrases(),
            &[(1000, 2000, 1000 - PAD_MS, 2000 + PAD_MS)],
        );
        assert!(
            run.outputs
                .iter()
                .skip(closed_in)
                .all(|(_, o)| o.phrases.is_empty()),
            "the old speech opened a second phrase"
        );
    }

    // ---- Acceptance 3: the failure branch ---------------------------------------------------

    /// The detector's error on its 5th call is neither dropped nor read as silence: the
    /// window and the rest of the track go to the energy detector, the phrase still comes
    /// out, `fell_back` is true in that one output and nowhere else, and the detector is
    /// not asked again.
    #[test]
    fn a_detector_error_falls_back_to_energy_for_the_rest_and_reports_it_once() {
        let tape = Tape::new(5000, &[(600, 2100)]);
        let fake = Fake::failing(5);
        let mut run = Run::with_fake(Track::Mic, tape, &fake);
        // Calls 1 to 4 (the steps at 250, 500, 750, 1000) open the phrase at 600.
        run.feed_to(1000, 250);
        assert!(run.quiet(), "{:?}", run.phrases());
        // Call 5, the step at 1250, fails inside the block 1000..1250.
        run.feed(250);
        one_energy_phrase(&run, (600, 600), (2070, 2160), (600, 2100));
        assert_eq!(run.fallbacks(), [1250]);
        assert_eq!(fake.calls().len(), 5);
    }

    /// No detector (FR-008): the energy threshold is used from the first detection, and
    /// that is reported once, in the output of that first detection.
    /// Bite: no phrase without a detector; `fell_back` never, or always.
    #[test]
    fn no_detector_uses_energy_from_the_first_detection_and_reports_it_once() {
        let tape = Tape::new(5000, &[(600, 2100)]);
        let mut run = Run::new(Track::System, tape, None);
        run.feed_to(250, 250);
        assert_eq!(run.fallbacks(), [250]);
        run.feed(250);
        assert_eq!(run.fallbacks(), [250]);
        one_energy_phrase(&run, (570, 600), (2070, 2160), (600, 2100));
    }

    /// The first error can be the break's own detection of the unanalysed tail: the
    /// phrase still comes out of `break_at`, with the energy spans of the whole window
    /// (so its speech_end reaches the break), `fell_back` travels with that output, and
    /// the detector is not asked again afterwards.
    #[test]
    fn a_first_error_inside_break_at_falls_back_and_reports_it_once_in_its_output() {
        let tape = Tape::new(6000, &[(1000, 2400), (3000, 3600)]);
        let fake = Fake::failing(10);
        let mut run = Run::with_fake(Track::Mic, tape, &fake);
        // The steps at 250 ..= 2250 (calls 1 to 9) open the phrase at 1000; the block
        // 2250..2400 brings no step, so its speech is not analysed.
        run.feed_to(2400, 250);
        assert_eq!(fake.calls().len(), 9);
        assert!(run.quiet(), "{:?}", run.phrases());
        // Call 10 is the break's: it fails.
        run.brk();
        let phrases = run.phrases();
        let [p] = phrases.as_slice() else {
            panic!("expected one phrase at the break, got {phrases:?}");
        };
        assert_eq!(p.start, CaptureStamp::from_ms(BASE_MS + 1000), "{p:?}");
        let end = p.speech_end.ns() / 1_000_000;
        assert!(
            (BASE_MS + 2370..=BASE_MS + 2400).contains(&end),
            "speech_end of {p:?}"
        );
        assert_eq!(range(&p.audio), (1000 - PAD_MS, 2400), "audio of {p:?}");
        assert_eq!(run.fallbacks(), [2400]);
        run.feed(250);
        assert_eq!(fake.calls().len(), 10, "the detector was asked again");
        assert_eq!(run.fallbacks(), [2400], "the fallback was reported twice");
        let phrases = run.phrases();
        let [first, second] = phrases.as_slice() else {
            panic!("expected two phrases, got {phrases:?}");
        };
        assert_eq!(first, p);
        energy(second, (2970, 3000), (3600, 3660), (3000, 3600));
    }

    /// Each track's cutter reports its own fallback, once per track: two cutters share one
    /// detector and it fails on its second call, which is the system track's first. That
    /// cutter falls back and says so once; the microphone's goes on asking the detector
    /// (the calls after the failed one answer) and never reports a fallback.
    #[test]
    fn each_tracks_cutter_reports_its_own_fallback() {
        let fake = Fake::failing(2);
        let mut mic = Run::with_fake(Track::Mic, Tape::new(5000, &[(600, 2100)]), &fake);
        let mut sys = Run::with_fake(Track::System, Tape::new(5000, &[(600, 2100)]), &fake);
        mic.feed_to(250, 250);
        sys.feed_to(250, 250);
        assert!(mic.fallbacks().is_empty());
        assert_eq!(sys.fallbacks(), [250]);
        mic.feed(250);
        sys.feed(250);
        assert_eq!(
            fake.calls().len(),
            21,
            "a cutter asked the detector again after its error"
        );
        assert!(
            mic.fallbacks().is_empty(),
            "the microphone track reported a fallback"
        );
        assert_eq!(sys.fallbacks(), [250]);
        check(
            Track::Mic,
            &mic.phrases(),
            &[(600, 2100, 600 - PAD_MS, 2100 + PAD_MS)],
        );
        one_energy_phrase(&sys, (570, 600), (2070, 2160), (600, 2100));
    }
}
