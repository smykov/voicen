//! The phrase cutter (spec 008, contracts/core-subtitles.md "Phrase cutter"; T-306).
//! Red tests only until the develop stage: the module holds nothing but its test module.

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
