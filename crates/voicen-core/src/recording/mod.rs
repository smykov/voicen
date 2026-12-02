//! The recording state machine (spec 001 data-model "Recording"): hold mode
//! (FR-02, T-042), toggle mode, the 10-minute maximum and Esc cancel (FR-03, FR-22,
//! T-009).
//!
//! [`RecordingController`] is the only place in core that decides a recording
//! starts or ends and the only constructor of a [`FinishedRecording`]. It is
//! sans-IO: no threads, no capture, no clock. Every instant comes from the
//! caller's event (the hotkey thread stamps press and release), so worker or lock
//! delay never counts in the 0.3 s hold. It owns the [`IndicatorState`]: the
//! indicator changes only inside controller methods.
//!
//! Every end of a recording is decided here, with the mode of the press that
//! started it (P-013): a hold recording ends at its release, a toggle recording at
//! the next press (its releases are ignored, no [`MIN_HOLD`]), either at
//! [`MAX_LENGTH`] (a [`tick`](RecordingController::tick)), and either by Esc
//! ([`cancel`](RecordingController::cancel), nothing sent).
//!
//! One recording yields at most one [`FinishedRecording`]: the stopping event
//! hands out a [`StopTicket`] (not `Clone`, built only here) and goes idle at
//! once, and `finish` consumes the ticket. A hold under [`MIN_HOLD`], a cancel, a
//! capture error or a stale id yields none.
//!
//! The overlay message of a failure or notice lasts 3 s from the event that
//! raised it ([`MESSAGE_DURATION`]). A message raised during a live recording
//! (for example `finish(Err)` of the previous recording, FR-029) is not shown
//! while the recording is on; after its release it is shown for the rest of its
//! 3 s, and not at all if they have passed. A press drops the message (it is
//! not shown again); a later failure or notice replaces it.
//!
//! Every message the controller shows is also put in its outbox, once, as an
//! [`Offer`] (T-007, invariant I1): the dictation session drains it with
//! [`take_offers`](RecordingController::take_offers) after each locked call and
//! hands it to the `platform::Notifier` outside its lock, so a message a later
//! press drops from the overlay is still offered.
//!
//! The dictation session (`crate::dictation`, T-051) calls
//! `settings::gate::dictation_gate` before a press that starts a recording; the
//! engine = none check is not repeated here.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

pub mod indicator;

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use crate::audio::AudioBuffer;
use crate::failure::FailureReason;
use crate::i18n::{self, MessageId};
use crate::platform::{PendingId, ToastAction};
use crate::settings::Mode;

use indicator::{IndicatorInputs, ShownMessage};
pub use indicator::{IndicatorState, JobEnd, OverlayState, TrayState, MESSAGE_DURATION};

/// A hold shorter than this is discarded silently (FR-02); exactly 300 ms is kept.
pub const MIN_HOLD: Duration = Duration::from_millis(300);

/// The longest recording, in either mode (FR-03, decision #1): at exactly this
/// length it is stopped, sent on and `notice.max_length` is shown.
pub const MAX_LENGTH: Duration = Duration::from_secs(600);

/// A message the controller showed, for the notifier (T-007): its id and params as
/// the overlay carries them, and the one toast button of a [`JobEnd::Failed`]
/// ([`FailureReason::toast_action`] of the pending recording the job left; T-246),
/// `None` for every other message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub id: MessageId,
    pub params: Vec<(&'static str, String)>,
    pub action: Option<ToastAction>,
}

/// A Retry click's place in the job queue (T-007), issued by
/// [`RecordingController::retry_queued`] at the click, so the overlay shows
/// `Processing` until the worker ends it. Not a [`RecordingId`]: a retry is no new
/// recording (the log keeps the original recording's number).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RetryKey(u64);

/// What the controller counts as a queued job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum QueueKey {
    Recording(RecordingId),
    Retry(RetryKey),
}

/// One recording, monotonic per controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RecordingId(u64);

impl RecordingId {
    /// The number behind the id (T-008: the `rec=` of a dictation log line).
    pub fn get(self) -> u64 {
        self.0
    }
}

/// Why a recording ended, the `end` of `RecordingEnded` (data-model "Recording").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingEnd {
    /// Hold released after at least [`MIN_HOLD`].
    Released,
    /// Hold released before [`MIN_HOLD`]: [`Release::Discarded`], nothing sent.
    TooShort,
    /// Toggle recording stopped by the next press.
    Toggled,
    /// Stopped at [`MAX_LENGTH`] (either mode); sent on with `notice.max_length`.
    MaxLength,
    /// Esc during the recording: nothing sent.
    Cancelled,
    /// The capture ended without being asked to (T-012, spec 001 FR-031: the
    /// device was unplugged or failed), in either mode: the audio so far is sent on
    /// like a release, with no [`MIN_HOLD`] check.
    DeviceLost,
    /// The machine went to sleep during the recording (T-010, spec 001 edge case
    /// "sleep while recording"), in either mode: the audio so far is sent on like
    /// [`DeviceLost`](Self::DeviceLost), with no [`MIN_HOLD`] check.
    Suspended,
}

/// The capture failure the shell reports (contracts/core-traits.md `CaptureError`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureError {
    NoDevice,
    AccessDenied,
    DeviceBusy,
    /// OS error text; never copied into a [`FailureReason`].
    Other(String),
}

/// The closed reason set of "microphone unavailable" (contracts/messages.md `mic_reason.*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicCause {
    NoDevice,
    AccessDenied,
    Busy,
    Other,
}

impl MicCause {
    /// The cause of a capture error. `Other`'s OS text is dropped here (P-009).
    pub fn of(err: &CaptureError) -> MicCause {
        match err {
            CaptureError::NoDevice => MicCause::NoDevice,
            CaptureError::AccessDenied => MicCause::AccessDenied,
            CaptureError::DeviceBusy => MicCause::Busy,
            CaptureError::Other(_) => MicCause::Other,
        }
    }

    /// The `mic_reason.*` text, the `{reason}` of `failure.microphone_unavailable`.
    pub fn message_id(self) -> MessageId {
        match self {
            MicCause::NoDevice => i18n::MIC_REASON_NO_DEVICE,
            MicCause::AccessDenied => i18n::MIC_REASON_ACCESS_DENIED,
            MicCause::Busy => i18n::MIC_REASON_BUSY,
            MicCause::Other => i18n::MIC_REASON_OTHER,
        }
    }
}

/// Result of [`RecordingController::press`] (a hold-mode press).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Start(RecordingId),
    /// Any press while recording.
    Ignored,
}

/// Result of [`RecordingController::press_with_mode`].
#[derive(Debug)]
pub enum PressOutcome<C> {
    /// From idle: a recording started.
    Start(RecordingId),
    /// A press during a toggle recording: stop the capture and pass the audio to
    /// [`RecordingController::finish`] (end [`RecordingEnd::Toggled`]).
    Stop(StopTicket<C>),
    /// A press during a hold recording (auto-repeat).
    Ignored,
}

/// Result of [`RecordingController::release`].
#[derive(Debug)]
pub enum Release<C> {
    /// Stop the capture and pass the audio to [`RecordingController::finish`].
    Stop(StopTicket<C>),
    /// Held shorter than [`MIN_HOLD`]: nothing is sent.
    Discarded { id: RecordingId, held: Duration },
    /// No recording on.
    Ignored,
}

impl<C> Release<C> {
    /// How the recording ended: the ticket's end for `Stop` (`Released`; the same
    /// value comes back as [`FinishedRecording::end`]), `TooShort` for `Discarded`,
    /// `None` for `Ignored` (no recording).
    pub fn end(&self) -> Option<RecordingEnd> {
        match self {
            Release::Stop(ticket) => Some(ticket.end),
            Release::Discarded { .. } => Some(RecordingEnd::TooShort),
            Release::Ignored => None,
        }
    }

    /// The hold the release decided on (the `duration_ms` of `RecordingEnded`):
    /// release instant minus press instant, saturating at zero, for `Stop` and
    /// `Discarded`; `None` for `Ignored`.
    pub fn held(&self) -> Option<Duration> {
        match self {
            Release::Stop(ticket) => Some(ticket.held()),
            Release::Discarded { held, .. } => Some(*held),
            Release::Ignored => None,
        }
    }
}

/// The right to finish one recording. Not `Clone`; built only by the controller.
#[derive(Debug)]
pub struct StopTicket<C> {
    id: RecordingId,
    ctx: C,
    started_at: Instant,
    stopped_at: Instant,
    end: RecordingEnd,
}

impl<C> StopTicket<C> {
    pub fn id(&self) -> RecordingId {
        self.id
    }

    /// How the recording ended (comes back as [`FinishedRecording::end`]).
    pub fn end(&self) -> RecordingEnd {
        self.end
    }

    /// The recording's length (the `duration_ms` of `RecordingEnded`): stop
    /// instant minus press instant, saturating at zero.
    pub fn held(&self) -> Duration {
        self.stopped_at.saturating_duration_since(self.started_at)
    }
}

/// A recording ready for a job. Built only by [`RecordingController::finish`].
#[derive(Debug)]
pub struct FinishedRecording<C> {
    id: RecordingId,
    audio: AudioBuffer,
    ctx: C,
    started_at: Instant,
    stopped_at: Instant,
    end: RecordingEnd,
}

impl<C> FinishedRecording<C> {
    pub fn id(&self) -> RecordingId {
        self.id
    }
    pub fn audio(&self) -> &AudioBuffer {
        &self.audio
    }
    pub fn ctx(&self) -> &C {
        &self.ctx
    }
    /// The press instant.
    pub fn started_at(&self) -> Instant {
        self.started_at
    }
    /// The instant of the stopping event (release, press, the max-length tick),
    /// not the instant the capture finished stopping.
    pub fn stopped_at(&self) -> Instant {
        self.stopped_at
    }
    pub fn end(&self) -> RecordingEnd {
        self.end
    }
}

/// The recording that is on.
#[derive(Debug)]
struct Live<C> {
    id: RecordingId,
    ctx: C,
    started_at: Instant,
    /// The mode of the press that started it; it governs the recording.
    mode: Mode,
}

impl<C> Live<C> {
    fn into_ticket(self, stopped_at: Instant, end: RecordingEnd) -> StopTicket<C> {
        StopTicket {
            id: self.id,
            ctx: self.ctx,
            started_at: self.started_at,
            stopped_at,
            end,
        }
    }

    /// When the recording reaches [`MAX_LENGTH`] (`None` past the clock's range).
    fn max_deadline(&self) -> Option<Instant> {
        self.started_at.checked_add(MAX_LENGTH)
    }
}

/// The recording controller. `C` is opaque context taken at press and
/// returned with the recording (the session passes `pipeline::PressContext`).
///
/// Methods take `&mut self` and run no threads; the dictation session serialises
/// the calls under its one lock (T-051).
#[derive(Debug)]
pub struct RecordingController<C> {
    live: Option<Live<C>>,
    next_id: u64,
    /// Recordings handed to a job (counted at `finish(Ok)`) and Retry clicks
    /// (counted at `retry_queued`) whose job has not ended.
    queued: BTreeSet<QueueKey>,
    next_retry: u64,
    /// Tray `Error`: the last job or capture failed; cleared by a delivery or the
    /// tray menu.
    error: bool,
    /// Tray `HotkeyError`: the last hotkey registration failed; cleared only by a
    /// successful one.
    hotkey_error: bool,
    /// The session's worker ended without a shutdown (T-211): sticky until the
    /// process ends. Keeps tray `Error` whatever clears `error`, and no job is
    /// counted any more.
    worker_stopped: bool,
    message: Option<ShownMessage>,
    /// Every message shown since the last `take_offers`, in order.
    outbox: Vec<Offer>,
    indicator: IndicatorState,
}

impl<C> Default for RecordingController<C> {
    fn default() -> Self {
        Self::new()
    }
}

impl<C> RecordingController<C> {
    pub fn new() -> Self {
        let mut c = RecordingController {
            live: None,
            next_id: 0,
            queued: BTreeSet::new(),
            next_retry: 0,
            error: false,
            hotkey_error: false,
            worker_stopped: false,
            message: None,
            outbox: Vec::new(),
            indicator: IndicatorState::default(),
        };
        c.refresh();
        c
    }

    /// A hold-mode press at `at`: from idle it starts a hold recording, like
    /// [`press_with_mode`](Self::press_with_mode) with [`Mode::Hold`]; while any
    /// recording is on it is ignored and changes nothing (it never stops one).
    pub fn press(&mut self, at: Instant, ctx: C) -> Press {
        if self.live.is_some() {
            return Press::Ignored;
        }
        match self.press_with_mode(at, Mode::Hold, ctx) {
            PressOutcome::Start(id) => Press::Start(id),
            PressOutcome::Stop(_) | PressOutcome::Ignored => Press::Ignored,
        }
    }

    /// Hotkey pressed at `at`, with the recording mode of the press's settings
    /// snapshot. From idle (after `settings::gate::dictation_gate`) it starts a
    /// recording governed by `mode` and drops any overlay message (not re-shown).
    /// While recording, the mode of the press that started the recording decides
    /// ([`press_while_live`](Self::press_while_live)); `mode` and `ctx` are unused.
    pub fn press_with_mode(&mut self, at: Instant, mode: Mode, ctx: C) -> PressOutcome<C> {
        if let Some(outcome) = self.press_while_live(at) {
            return outcome;
        }
        let id = RecordingId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        self.live = Some(Live {
            id,
            ctx,
            started_at: at,
            mode,
        });
        self.message = None;
        self.refresh();
        PressOutcome::Start(id)
    }

    /// A press at `at` while a recording is on, decided without a press context
    /// (the session takes none for a press that cannot start a recording): a hold
    /// recording ignores it (auto-repeat); a toggle recording ends with a ticket
    /// (end `Toggled`, `stopped_at = at`, no [`MIN_HOLD`]) and the controller is idle
    /// once this returns. `None` while idle (the press would start a recording).
    pub fn press_while_live(&mut self, at: Instant) -> Option<PressOutcome<C>> {
        if self.live.as_ref()?.mode == Mode::Hold {
            return Some(PressOutcome::Ignored);
        }
        let live = self.live.take()?;
        self.expire(at);
        self.refresh();
        Some(PressOutcome::Stop(
            live.into_ticket(at, RecordingEnd::Toggled),
        ))
    }

    /// Hotkey released at `at`. For a hold recording the controller is idle once
    /// this returns; the hold is measured between the two event instants,
    /// saturating at zero (a release stamped before its press is a zero hold). A
    /// toggle recording ignores its releases and stays on.
    pub fn release(&mut self, at: Instant) -> Release<C> {
        if !self.live.as_ref().is_some_and(|l| l.mode == Mode::Hold) {
            return Release::Ignored;
        }
        let Some(live) = self.live.take() else {
            return Release::Ignored;
        };
        self.expire(at);
        self.refresh();
        let held = at.saturating_duration_since(live.started_at);
        if held < MIN_HOLD {
            return Release::Discarded { id: live.id, held };
        }
        Release::Stop(live.into_ticket(at, RecordingEnd::Released))
    }

    /// Esc at `at` (FR-22): the recording that is on ends with nothing sent (no
    /// ticket, no job, no message) and its id is returned; its later release does
    /// nothing. While idle, or while a stopped recording is being finished, it
    /// returns `None` and changes nothing (a queued job goes on).
    pub fn cancel(&mut self, at: Instant) -> Option<RecordingId> {
        let live = self.live.take()?;
        self.expire(at);
        self.refresh();
        Some(live.id)
    }

    /// The capture for `id` could not be opened or failed before release. For the
    /// live id: idle, the "microphone unavailable" message for 3 s and tray
    /// `Error`, and the reason is returned. A stale id returns `None` and changes
    /// nothing.
    pub fn capture_failed(
        &mut self,
        id: RecordingId,
        err: CaptureError,
        at: Instant,
    ) -> Option<FailureReason> {
        if self.live.as_ref().map(|l| l.id) != Some(id) {
            return None;
        }
        self.live = None;
        let reason = mic_unavailable(&err);
        self.fail(&reason, at);
        Some(reason)
    }

    /// The capture for `ticket` stopped with `audio`. `Ok` queues a job for the
    /// recording (overlay `Processing` until [`job_finished`](Self::job_finished));
    /// `Err` queues nothing and shows the failure like
    /// [`capture_failed`](Self::capture_failed).
    pub fn finish(
        &mut self,
        ticket: StopTicket<C>,
        audio: Result<AudioBuffer, CaptureError>,
        at: Instant,
    ) -> Result<FinishedRecording<C>, FailureReason> {
        let StopTicket {
            id,
            ctx,
            started_at,
            stopped_at,
            end,
        } = ticket;
        self.expire(at);
        match audio {
            Ok(audio) => {
                self.queued.insert(QueueKey::Recording(id));
                self.refresh();
                Ok(FinishedRecording {
                    id,
                    audio,
                    ctx,
                    started_at,
                    stopped_at,
                    end,
                })
            }
            Err(err) => {
                let reason = mic_unavailable(&err);
                self.fail(&reason, at);
                Err(reason)
            }
        }
    }

    /// The job of recording `id` ended. An id with no queued job (unknown, or
    /// already ended) changes nothing. Like
    /// [`job_finished_pending`](Self::job_finished_pending) with no pending
    /// recording.
    pub fn job_finished(&mut self, id: RecordingId, end: JobEnd, at: Instant) {
        self.job_finished_pending(id, end, None, at);
    }

    /// The job of recording `id` ended with `end`, leaving `pending` as the pending
    /// recording (`pipeline::JobReport::pending`): the message of the end is
    /// offered with the failure's toast action ([`FailureReason::toast_action`] of
    /// `pending`) when the end is `Failed`, and with no action otherwise. An id with no queued job changes nothing.
    pub fn job_finished_pending(
        &mut self,
        id: RecordingId,
        end: JobEnd,
        pending: Option<PendingId>,
        at: Instant,
    ) {
        self.end_job(QueueKey::Recording(id), end, pending, at);
    }

    /// A Retry click at `at` (T-007): counts a queued job under a new key, so the
    /// overlay shows `Processing` until the worker ends it with
    /// [`retry_finished`](Self::retry_finished) or
    /// [`retry_dropped`](Self::retry_dropped).
    pub fn retry_queued(&mut self, at: Instant) -> RetryKey {
        let key = RetryKey(self.next_retry);
        self.next_retry = self.next_retry.saturating_add(1);
        self.expire(at);
        self.queued.insert(QueueKey::Retry(key));
        self.refresh();
        key
    }

    /// The retry job `key` ran and ended with `end`, leaving `pending`: by the same
    /// rule as [`job_finished_pending`](Self::job_finished_pending), except that a
    /// `Notice` end (the engine now finds no speech: the pending recording is
    /// deleted, the failure it retried is over) also clears tray `Error`, as a
    /// delivery does.
    pub fn retry_finished(
        &mut self,
        key: RetryKey,
        end: JobEnd,
        pending: Option<PendingId>,
        at: Instant,
    ) {
        if matches!(end, JobEnd::Notice(_)) && self.queued.contains(&QueueKey::Retry(key)) {
            self.error = false;
        }
        self.end_job(QueueKey::Retry(key), end, pending, at);
    }

    /// The retry `key` found nothing to retry (no pending recording, or a stale
    /// id): its queued entry ends with no message, no offer and no tray change.
    pub fn retry_dropped(&mut self, key: RetryKey, at: Instant) {
        if !self.queued.remove(&QueueKey::Retry(key)) {
            return;
        }
        self.expire(at);
        self.refresh();
    }

    /// The messages shown since the last call, in order, each once (the session's
    /// notifier drain).
    pub fn take_offers(&mut self) -> Vec<Offer> {
        std::mem::take(&mut self.outbox)
    }

    fn end_job(&mut self, key: QueueKey, end: JobEnd, pending: Option<PendingId>, at: Instant) {
        if !self.queued.remove(&key) {
            return;
        }
        self.expire(at);
        match end {
            JobEnd::Delivered { notice } => {
                self.error = false;
                if let Some(notice) = notice {
                    self.show(notice, Vec::new(), at);
                }
            }
            JobEnd::DeliveredSkipped { reason, delivery } => {
                self.error = true;
                let (id, params) = crate::post_process::skip_message(&reason, delivery);
                self.show(id, params, at);
            }
            JobEnd::Notice(notice) => self.show(notice, Vec::new(), at),
            JobEnd::Failed(reason) => {
                self.error = true;
                let action = reason.toast_action(pending);
                self.show_offer(reason.message_id(), reason.message_params(), action, at);
            }
        }
        self.refresh();
    }

    /// The tray menu was opened: clears tray `Error`, except the one of a stopped
    /// worker ([`worker_stopped`](Self::worker_stopped)), which stays until restart.
    pub fn tray_menu_opened(&mut self, at: Instant) {
        self.expire(at);
        self.error = false;
        self.refresh();
    }

    /// The session's worker ended without a shutdown at `at` (T-211, decision
    /// #274 Q1). The first call drops every queued job (recordings and retries),
    /// shows [`FAILURE_INTERNAL`](i18n::FAILURE_INTERNAL) for 3 s from `at` (one
    /// offer, no retry id) and sets tray `Error` for good: neither the tray menu
    /// nor a later job end clears it (`HotkeyError` still outranks it). Returns
    /// `true` for that first call; a later call changes nothing and returns
    /// `false`.
    pub fn worker_stopped(&mut self, at: Instant) -> bool {
        if self.worker_stopped {
            return false;
        }
        self.worker_stopped = true;
        self.queued.clear();
        self.expire(at);
        self.show(i18n::FAILURE_INTERNAL, Vec::new(), at);
        self.refresh();
        true
    }

    /// `true` once [`worker_stopped`](Self::worker_stopped) was called: no input
    /// may queue a job or open a capture any more.
    pub fn is_worker_stopped(&self) -> bool {
        self.worker_stopped
    }

    /// An input that needed the stopped worker (a press from idle, a stop that
    /// keeps audio, a Retry) was refused at `at`: shows
    /// [`FAILURE_INTERNAL`](i18n::FAILURE_INTERNAL) again (overlay and one offer),
    /// nothing else changes. Does nothing while the worker runs.
    pub fn worker_refused(&mut self, at: Instant) {
        if !self.worker_stopped {
            return;
        }
        self.expire(at);
        self.show(i18n::FAILURE_INTERNAL, Vec::new(), at);
        self.refresh();
    }

    /// The hotkey registration result (T-051): `false` sets tray `HotkeyError`
    /// (above every other tray state); only `true` clears it (FR-011, FR-028;
    /// data-model "HotkeyError is cleared only by a successful registration").
    /// Nothing else changes (tray `Error` and a message whose 3 s have not passed
    /// stay).
    pub fn hotkey_registration(&mut self, registered: bool, at: Instant) {
        self.expire(at);
        self.hotkey_error = !registered;
        self.refresh();
    }

    /// A notice raised outside a job (T-051, T-006 Q8 -> decision #64; for
    /// example `notice.choose_engine` when engine = none blocks a press): the
    /// message for 3 s from `at`, tray unchanged, by the same rule as
    /// `JobEnd::Notice`.
    pub fn notice(&mut self, id: MessageId, at: Instant) {
        self.notice_with(id, Vec::new(), at);
    }

    /// A notice with message parameters (T-012: `notice.mic_fallback` with
    /// `device`), by the same rule as [`notice`](Self::notice).
    pub fn notice_with(&mut self, id: MessageId, params: Vec<(&'static str, String)>, at: Instant) {
        self.expire(at);
        self.show(id, params, at);
        self.refresh();
    }

    /// The capture of `id` ended at `at` without being asked to (T-012, spec 001
    /// FR-031). For the live id, in either mode: a ticket (end
    /// [`RecordingEnd::DeviceLost`], `stopped_at = at`, no [`MIN_HOLD`]) and the
    /// controller is idle once this returns; its later release or press is
    /// decided from idle. A stale id, or idle, returns `None` and changes nothing.
    pub fn device_lost(&mut self, id: RecordingId, at: Instant) -> Option<StopTicket<C>> {
        if self.live.as_ref().map(|l| l.id) != Some(id) {
            return None;
        }
        let live = self.live.take()?;
        self.expire(at);
        self.refresh();
        Some(live.into_ticket(at, RecordingEnd::DeviceLost))
    }

    /// The machine is going to sleep at `at` (T-010). The live recording, whatever
    /// its id and mode, ends with a ticket (end [`RecordingEnd::Suspended`],
    /// `stopped_at = at`, no [`MIN_HOLD`]) and the controller is idle once this
    /// returns; its later release or press is decided from idle. Idle returns
    /// `None` and changes nothing.
    pub fn suspend(&mut self, at: Instant) -> Option<StopTicket<C>> {
        let live = self.live.take()?;
        self.expire(at);
        self.refresh();
        Some(live.into_ticket(at, RecordingEnd::Suspended))
    }

    /// `true` while the last hotkey registration result was a failure (tray
    /// `HotkeyError`).
    pub fn hotkey_error(&self) -> bool {
        self.hotkey_error
    }

    /// The id of the recording that is on, if any (T-051: the session asks this
    /// instead of keeping its own flag, P-010).
    pub fn live_id(&self) -> Option<RecordingId> {
        self.live.as_ref().map(|l| l.id)
    }

    /// The mode of the recording that is on, if any: the mode of the press that
    /// started it, fixed for its whole life (T-212: the session judges an Esc
    /// claim's result by it).
    pub fn live_mode(&self) -> Option<Mode> {
        self.live.as_ref().map(|l| l.mode)
    }

    /// Timer callback: expires the overlay message (at exactly its `until`), and
    /// ends a recording that has reached [`MAX_LENGTH`] (at exactly its length, in
    /// either mode) with a ticket (end `MaxLength`, `stopped_at = at`): the
    /// controller is idle once this returns and `notice.max_length` is shown for
    /// 3 s from `at`, tray unchanged.
    pub fn tick(&mut self, at: Instant) -> Option<StopTicket<C>> {
        self.expire(at);
        let due = self
            .live
            .as_ref()
            .and_then(Live::max_deadline)
            .is_some_and(|deadline| at >= deadline);
        let ticket = if due {
            self.live
                .take()
                .map(|live| live.into_ticket(at, RecordingEnd::MaxLength))
        } else {
            None
        };
        if ticket.is_some() {
            self.show(i18n::NOTICE_MAX_LENGTH, Vec::new(), at);
        }
        self.refresh();
        ticket
    }

    /// When the timer should call [`tick`](Self::tick) next: the earlier of the
    /// message's expiry and the live recording's [`MAX_LENGTH`].
    pub fn next_deadline(&self) -> Option<Instant> {
        let message = self.message.as_ref().map(|m| m.until);
        let max = self.live.as_ref().and_then(Live::max_deadline);
        match (message, max) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    pub fn indicator(&self) -> &IndicatorState {
        &self.indicator
    }

    /// Show `reason` for 3 s and set tray `Error`.
    fn fail(&mut self, reason: &FailureReason, at: Instant) {
        self.expire(at);
        self.error = true;
        self.show(reason.message_id(), reason.message_params(), at);
        self.refresh();
    }

    fn show(&mut self, id: MessageId, params: Vec<(&'static str, String)>, at: Instant) {
        self.show_offer(id, params, None, at);
    }

    /// The one setter of the overlay message; every message it sets is also put in
    /// the outbox (I1).
    fn show_offer(
        &mut self,
        id: MessageId,
        params: Vec<(&'static str, String)>,
        action: Option<ToastAction>,
        at: Instant,
    ) {
        self.outbox.push(Offer {
            id,
            params: params.clone(),
            action,
        });
        self.message = Some(ShownMessage {
            id,
            params,
            until: at + MESSAGE_DURATION,
        });
    }

    fn expire(&mut self, at: Instant) {
        if self.message.as_ref().is_some_and(|m| at >= m.until) {
            self.message = None;
        }
    }

    /// Re-derive the indicator from the state; every mutating method ends here.
    fn refresh(&mut self) {
        self.indicator = IndicatorState::derive(&IndicatorInputs {
            hotkey_error: self.hotkey_error,
            recording: self.live.is_some(),
            // A stopped worker's Error is sticky: no `error = false` clears it.
            error: self.error || self.worker_stopped,
            message: self.message.clone(),
            queued_jobs: self.queued.len(),
        });
    }
}

fn mic_unavailable(err: &CaptureError) -> FailureReason {
    FailureReason::MicrophoneUnavailable {
        cause: MicCause::of(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::failure::TimeoutOrigin;
    use crate::i18n::{self, MessageId};

    /// Opaque context standing in for T-001's `StartWindow`.
    type Ctx = &'static str;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn audio() -> AudioBuffer {
        AudioBuffer::from_16k_mono(vec![1, -2, 3, -4, 5])
    }

    fn idle() -> IndicatorState {
        IndicatorState {
            tray: TrayState::Idle,
            overlay: OverlayState::Hidden,
        }
    }

    /// Any notice id (the controller treats it as opaque).
    const NOTICE: MessageId = i18n::NOTICE_SETTINGS_RESET;

    fn start(c: &mut RecordingController<Ctx>, at: Instant, ctx: Ctx) -> RecordingId {
        match c.press(at, ctx) {
            Press::Start(id) => id,
            Press::Ignored => panic!("press from idle was ignored"),
        }
    }

    fn stop(c: &mut RecordingController<Ctx>, at: Instant) -> StopTicket<Ctx> {
        match c.release(at) {
            Release::Stop(t) => t,
            other => panic!("expected Stop, got {other:?}"),
        }
    }

    /// press at t0, release at t0 + held, finish with `audio()`.
    fn record(
        c: &mut RecordingController<Ctx>,
        t0: Instant,
        held: Duration,
    ) -> FinishedRecording<Ctx> {
        start(c, t0, "window");
        let ticket = stop(c, t0 + held);
        match c.finish(ticket, Ok(audio()), t0 + held + ms(5)) {
            Ok(f) => f,
            Err(e) => panic!("finish failed: {e:?}"),
        }
    }

    fn message(id: MessageId, params: Vec<(&'static str, String)>, at: Instant) -> OverlayState {
        OverlayState::Message {
            id,
            params,
            until: at + Duration::from_secs(3),
        }
    }

    /// The "microphone unavailable" overlay for a failure at `at`, with the
    /// `reason` param spelled as the catalog id (contracts/messages.md), not
    /// derived from the code under test.
    fn mic_message(reason_id: &str, at: Instant) -> OverlayState {
        message(
            i18n::FAILURE_MICROPHONE_UNAVAILABLE,
            vec![("reason", reason_id.to_string())],
            at,
        )
    }

    // ---- AC1: hold length ------------------------------------------------------

    #[test]
    fn hold_of_at_least_300ms_gives_one_finished_recording() {
        // FR-02: 300 (boundary, kept), 301 and 4000 ms each yield exactly one
        // FinishedRecording carrying the captured audio, the press context, the
        // event instants and end = Released; the ticket is consumed, so a second
        // release is Ignored. Bite: `held > MIN_HOLD` (300 discarded), a release
        // that does not go idle (second release stops again), stopped_at taken
        // from finish's instant, ctx not returned.
        for held in [300u64, 301, 4000] {
            let t0 = crate::clock::instant();
            let mut c = RecordingController::<Ctx>::new();
            let id = start(&mut c, t0, "start-window");
            let ticket = stop(&mut c, t0 + ms(held));
            assert_eq!(ticket.id(), id, "held {held} ms: ticket id");
            let f = match c.finish(ticket, Ok(audio()), t0 + ms(held + 40)) {
                Ok(f) => f,
                Err(e) => panic!("held {held} ms: finish failed: {e:?}"),
            };
            assert_eq!(f.id(), id, "held {held} ms: id");
            assert_eq!(f.audio(), &audio(), "held {held} ms: audio");
            assert_eq!(*f.ctx(), "start-window", "held {held} ms: ctx");
            assert_eq!(f.started_at(), t0, "held {held} ms: started_at");
            assert_eq!(f.stopped_at(), t0 + ms(held), "held {held} ms: stopped_at");
            assert_eq!(f.end(), RecordingEnd::Released, "held {held} ms: end");
            assert!(
                matches!(c.release(t0 + ms(held + 50)), Release::Ignored),
                "held {held} ms: a second release must be Ignored"
            );
        }
    }

    #[test]
    fn hold_under_300ms_is_discarded_and_indicator_returns_to_idle() {
        // FR-02: 0, 1 and 299 ms -> Discarded with the hold length, no ticket, tray
        // Idle, overlay Hidden, no message and no timer. Bite: `held >= MIN_HOLD`
        // replaced by `>` on the wrong side, a Stop for short holds, the overlay
        // left on Recording/Processing, a message for the silent discard.
        for held in [0u64, 1, 299] {
            let t0 = crate::clock::instant();
            let mut c = RecordingController::<Ctx>::new();
            let id = start(&mut c, t0, "w");
            match c.release(t0 + ms(held)) {
                Release::Discarded { id: got, held: h } => {
                    assert_eq!(got, id, "held {held} ms: id");
                    assert_eq!(h, ms(held), "held {held} ms: held");
                }
                other => panic!("held {held} ms: expected Discarded, got {other:?}"),
            }
            assert_eq!(c.indicator(), &idle(), "held {held} ms: indicator");
            assert_eq!(c.next_deadline(), None, "held {held} ms: deadline");
            assert!(
                matches!(c.release(t0 + ms(held + 10)), Release::Ignored),
                "held {held} ms: a second release must be Ignored"
            );
        }
    }

    #[test]
    fn recording_ids_are_distinct_and_increasing() {
        // data-model: RecordingId is monotonic. Bite: a constant id (a stale
        // capture_failed or job_finished would then hit the live recording).
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let a = record(&mut c, t0, ms(500)).id();
        let b = record(&mut c, t0 + ms(1000), ms(500)).id();
        let d = record(&mut c, t0 + ms(2000), ms(500)).id();
        assert!(a < b && b < d, "ids not increasing: {a:?} {b:?} {d:?}");
    }

    // ---- AC2: indicator follows one job ----------------------------------------

    #[test]
    fn indicator_recording_then_processing_then_hidden() {
        // One job: press -> Recording/Recording; release -> tray Idle; finish ->
        // overlay Processing; Delivered (pasted) -> Hidden. Bite: no Recording on
        // press, no job counted at finish, the job not removed on Delivered.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let id = start(&mut c, t0, "w");
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Recording,
                overlay: OverlayState::Recording,
            },
            "after press"
        );
        let ticket = stop(&mut c, t0 + ms(1000));
        assert_eq!(c.indicator().tray, TrayState::Idle, "tray after release");
        assert!(c.finish(ticket, Ok(audio()), t0 + ms(1010)).is_ok());
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Idle,
                overlay: OverlayState::Processing,
            },
            "after finish"
        );
        c.job_finished(id, JobEnd::Delivered { notice: None }, t0 + ms(2000));
        assert_eq!(c.indicator(), &idle(), "after delivery");
        assert_eq!(c.next_deadline(), None);
    }

    #[test]
    fn failure_shows_message_for_3s_then_hidden_tray_error_until_delivery() {
        // Failed(Timeout) -> overlay Message until +3 s, tray Error, timer at +3 s;
        // tick before +3 s changes nothing; tick at +3 s -> Hidden (exactly 3 s
        // expires); tray Error stays until a later job is Delivered. Bite: no
        // expiry in tick, expiry at `>` instead of `>=`, Error cleared by the
        // tick, Delivered not clearing Error.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let a = record(&mut c, t0, ms(1000)).id();
        let tf = t0 + ms(5000);
        c.job_finished(
            a,
            JobEnd::Failed(FailureReason::Timeout {
                origin: TimeoutOrigin::Server,
            }),
            tf,
        );
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Error,
                overlay: message(i18n::FAILURE_TIMEOUT, vec![], tf),
            },
            "after failure"
        );
        assert_eq!(c.next_deadline(), Some(tf + Duration::from_secs(3)));
        c.tick(tf + ms(2999));
        assert_eq!(
            c.indicator().overlay,
            message(i18n::FAILURE_TIMEOUT, vec![], tf),
            "tick before expiry"
        );
        c.tick(tf + ms(3000));
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Error,
                overlay: OverlayState::Hidden,
            },
            "after expiry"
        );
        assert_eq!(c.next_deadline(), None, "no timer after expiry");

        let b = record(&mut c, t0 + ms(10_000), ms(1000)).id();
        assert_eq!(
            c.indicator().tray,
            TrayState::Error,
            "Error survives a new job"
        );
        c.job_finished(b, JobEnd::Delivered { notice: None }, t0 + ms(12_000));
        assert_eq!(c.indicator(), &idle(), "Delivered clears Error");
    }

    #[test]
    fn tray_menu_opened_clears_error_but_not_the_message() {
        // data-model: Error is cleared by opening the tray menu. Bite: a no-op
        // tray_menu_opened, or one that also drops the overlay message.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let a = record(&mut c, t0, ms(1000)).id();
        let tf = t0 + ms(2000);
        let reason = FailureReason::CannotReach {
            host: "api.example.com".to_string(),
        };
        c.job_finished(a, JobEnd::Failed(reason.clone()), tf);
        assert_eq!(c.indicator().tray, TrayState::Error);
        c.tray_menu_opened(tf + ms(500));
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Idle,
                overlay: message(reason.message_id(), reason.message_params(), tf),
            }
        );
    }

    /// The declared `failure.internal` (T-211), looked up by its catalog id so this
    /// module compiles before the constant exists: the lookup panics, red on the
    /// assertion.
    fn failure_internal() -> MessageId {
        i18n::MESSAGE_IDS
            .iter()
            .copied()
            .find(|m| serde_json::to_value(m).is_ok_and(|v| v == "failure.internal"))
            .unwrap_or_else(|| panic!("failure.internal is declared with messages!"))
    }

    #[test]
    fn worker_stopped_shows_failure_internal_once_and_keeps_tray_error_until_restart() {
        // T-211 (decisions #274 Q1): the worker ended. The controller shows
        // `failure.internal` for 3 s (one offer, no retry id), tray Error, and the
        // Error is sticky: opening the tray menu, a hotkey registration result, a
        // later job end and the message's expiry never clear it. Bite:
        // `error` set but cleared by `tray_menu_opened` (the plain failure rule), the
        // message not offered, offered twice, a retry id on the offer.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let a = record(&mut c, t0, ms(1000)).id();
        let tf = t0 + ms(2000);
        assert!(c.take_offers().is_empty(), "premise: nothing offered yet");
        c.worker_stopped(tf);
        let offers = c.take_offers();
        assert_eq!(offers.len(), 1, "{offers:?}");
        let offer = offers.first().unwrap_or_else(|| panic!("{offers:?}"));
        assert_eq!(offer.id, failure_internal());
        assert!(offer.params.is_empty(), "{:?}", offer.params);
        assert_eq!(offer.action, None);
        let shown = IndicatorState {
            tray: TrayState::Error,
            overlay: message(failure_internal(), Vec::new(), tf),
        };
        assert_eq!(c.indicator(), &shown);

        c.tray_menu_opened(tf + ms(500));
        assert_eq!(c.indicator(), &shown, "the menu opening cleared the Error");
        c.hotkey_registration(true, tf + ms(600));
        assert_eq!(c.indicator(), &shown, "a registration cleared the Error");
        c.job_finished(a, JobEnd::Delivered { notice: None }, tf + ms(700));
        assert_eq!(c.indicator(), &shown, "a job end cleared the Error");

        assert!(c.tick(tf + ms(3000)).is_none());
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Error,
                overlay: OverlayState::Hidden,
            },
            "after the message: Error stays, the overlay is not left on Processing"
        );
        c.tray_menu_opened(tf + ms(4000));
        assert_eq!(c.indicator().tray, TrayState::Error);
        assert!(c.take_offers().is_empty(), "nothing else was offered");
    }

    #[test]
    fn worker_stopped_clears_every_queued_job_and_retry() {
        // T-211 failure branch "the worker dies while a job is queued": the queued
        // recordings and the queued retry are dropped with the notice, so the
        // overlay leaves Processing when the message expires. Bite: `queued` not
        // cleared (overlay back on Processing after the message, for ever), only the
        // recordings cleared, only the first entry cleared.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        record(&mut c, t0, ms(1000));
        record(&mut c, t0 + ms(5000), ms(1000));
        c.retry_queued(t0 + ms(8000));
        assert_eq!(c.indicator().overlay, OverlayState::Processing);
        let tf = t0 + ms(9000);
        c.worker_stopped(tf);
        assert!(c.tick(tf + ms(3000)).is_none());
        assert_eq!(
            c.indicator().overlay,
            OverlayState::Hidden,
            "a queued job was left behind"
        );
        assert_eq!(c.next_deadline(), None);
    }

    #[test]
    fn notice_shows_message_without_tray_error() {
        // Notice (no speech, paste manually) -> Message for 3 s, tray unchanged.
        // Bite: a notice treated as a failure (tray Error), or no message.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let a = record(&mut c, t0, ms(1000)).id();
        let tn = t0 + ms(2000);
        c.job_finished(a, JobEnd::Notice(NOTICE), tn);
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Idle,
                overlay: message(NOTICE, vec![], tn),
            }
        );
        assert_eq!(c.next_deadline(), Some(tn + Duration::from_secs(3)));
    }

    #[test]
    fn delivered_with_notice_shows_it_and_clears_error() {
        // CopiedOnly: Delivered{notice: Some} -> its message, and tray Error from
        // an earlier failure cleared. Bite: the notice ignored on Delivered, or
        // Error kept.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let a = record(&mut c, t0, ms(1000)).id();
        c.job_finished(
            a,
            JobEnd::Failed(FailureReason::Timeout {
                origin: TimeoutOrigin::Server,
            }),
            t0 + ms(2000),
        );
        let b = record(&mut c, t0 + ms(6000), ms(1000)).id();
        let td = t0 + ms(8000);
        c.job_finished(
            b,
            JobEnd::Delivered {
                notice: Some(NOTICE),
            },
            td,
        );
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Idle,
                overlay: message(NOTICE, vec![], td),
            }
        );
    }

    #[test]
    fn delivered_skipped_sets_tray_error_and_shows_the_skip_message() {
        // #91(3), spec 003 FR-009: a skipped post-processing is delivered (raw
        // text) but sets tray Error and shows the skip message with its params
        // for 3 s, after a paste (Pasted) and instead of `copied` (CopiedOnly).
        // A later plain Delivered clears Error. Bite: DeliveredSkipped treated as
        // Delivered (no Error), as Notice (no Error), the host param dropped, the
        // delivery notice shown instead of the skip.
        use crate::delivery::DeliveryResult;
        use crate::post_process::SkipReason;
        let t0 = crate::clock::instant();
        let reason = SkipReason::Unreachable {
            host: "llm.example.com:8443".to_string(),
        };
        for (i, delivery) in [DeliveryResult::Pasted, DeliveryResult::CopiedOnly]
            .into_iter()
            .enumerate()
        {
            let mut c = RecordingController::<Ctx>::new();
            let base = t0 + ms(i as u64 * 100_000);
            let a = record(&mut c, base, ms(1000)).id();
            let ts = base + ms(2000);
            c.job_finished(
                a,
                JobEnd::DeliveredSkipped {
                    reason: reason.clone(),
                    delivery,
                },
                ts,
            );
            assert_eq!(
                c.indicator(),
                &IndicatorState {
                    tray: TrayState::Error,
                    overlay: message(
                        reason.message_id(),
                        vec![("host", "llm.example.com:8443".to_string())],
                        ts
                    ),
                },
                "{delivery:?}"
            );
            assert_eq!(c.next_deadline(), Some(ts + Duration::from_secs(3)));
            c.tick(ts + ms(3000));
            assert_eq!(
                c.indicator().tray,
                TrayState::Error,
                "{delivery:?}: Error stays"
            );

            let b = record(&mut c, base + ms(10_000), ms(1000)).id();
            c.job_finished(b, JobEnd::Delivered { notice: None }, base + ms(12_000));
            assert_eq!(
                c.indicator(),
                &idle(),
                "{delivery:?}: Delivered clears Error"
            );
        }
    }

    #[test]
    fn delivered_skipped_with_copy_manual_shows_paste_manually_and_sets_error() {
        // #91(3): when the paste failed (CopyManual) the user must act, so
        // notice.copied_paste_manually is shown instead of the skip message;
        // tray Error is still set. Bite: the skip message shown, Error not set.
        use crate::delivery::DeliveryResult;
        use crate::post_process::SkipReason;
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let a = record(&mut c, t0, ms(1000)).id();
        let ts = t0 + ms(2000);
        c.job_finished(
            a,
            JobEnd::DeliveredSkipped {
                reason: SkipReason::Http { status: 502 },
                delivery: DeliveryResult::CopyManual,
            },
            ts,
        );
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Error,
                overlay: message(i18n::NOTICE_COPIED_PASTE_MANUALLY, vec![], ts),
            }
        );
    }

    #[test]
    fn new_recording_preempts_message_and_it_is_not_reshown() {
        // data-model: a new recording pre-empts the message display, and the
        // message is not re-shown. Tray: Recording over Error, Error after.
        // Bite: the message kept and shown again after a short (discarded) hold
        // that ends within its 3 s.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let a = record(&mut c, t0, ms(1000)).id();
        let tf = t0 + ms(2000);
        c.job_finished(
            a,
            JobEnd::Failed(FailureReason::Timeout {
                origin: TimeoutOrigin::Server,
            }),
            tf,
        );
        start(&mut c, tf + ms(1000), "w");
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Recording,
                overlay: OverlayState::Recording,
            },
            "during the new recording"
        );
        assert!(matches!(
            c.release(tf + ms(1100)),
            Release::Discarded { .. }
        ));
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Error,
                overlay: OverlayState::Hidden,
            },
            "after the discard, still inside the message's 3 s"
        );
        assert_eq!(c.next_deadline(), None);
    }

    #[test]
    fn message_wins_over_processing_and_processing_returns_after_expiry() {
        // Two queued jobs: the first fails -> Message (over Processing); after the
        // 3 s the second is still queued -> Processing. Bite: a job counter reset
        // on any job end, Processing over Message.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let a = record(&mut c, t0, ms(1000)).id();
        let b = record(&mut c, t0 + ms(1500), ms(1000)).id();
        let tf = t0 + ms(3000);
        c.job_finished(
            a,
            JobEnd::Failed(FailureReason::Timeout {
                origin: TimeoutOrigin::Server,
            }),
            tf,
        );
        assert_eq!(
            c.indicator().overlay,
            message(i18n::FAILURE_TIMEOUT, vec![], tf)
        );
        c.tick(tf + ms(3000));
        assert_eq!(c.indicator().overlay, OverlayState::Processing);
        c.job_finished(b, JobEnd::Delivered { notice: None }, tf + ms(4000));
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Idle,
                overlay: OverlayState::Hidden,
            }
        );
    }

    #[test]
    fn press_after_release_starts_while_previous_job_is_finishing() {
        // FR-029: the controller is idle as soon as release returns, so a new
        // press starts before the previous capture is finished; Recording wins
        // over Processing; jobs are keyed by id. Bite: release staying busy until
        // finish, a single job flag instead of a per-id set.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let a = start(&mut c, t0, "first");
        let ta = stop(&mut c, t0 + ms(1000));
        let b = start(&mut c, t0 + ms(1100), "second");
        assert_ne!(a, b);
        let fa = match c.finish(ta, Ok(audio()), t0 + ms(1200)) {
            Ok(f) => f,
            Err(e) => panic!("finish a: {e:?}"),
        };
        assert_eq!(*fa.ctx(), "first");
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Recording,
                overlay: OverlayState::Recording,
            },
            "b recording while a is queued"
        );
        let tb = stop(&mut c, t0 + ms(2000));
        let fb = match c.finish(tb, Ok(audio()), t0 + ms(2100)) {
            Ok(f) => f,
            Err(e) => panic!("finish b: {e:?}"),
        };
        assert_eq!(fb.id(), b);
        assert_eq!(*fb.ctx(), "second");
        c.job_finished(a, JobEnd::Delivered { notice: None }, t0 + ms(3000));
        assert_eq!(
            c.indicator().overlay,
            OverlayState::Processing,
            "b still queued"
        );
        c.job_finished(b, JobEnd::Delivered { notice: None }, t0 + ms(4000));
        assert_eq!(c.indicator(), &idle());
    }

    #[test]
    fn every_failure_reason_ends_a_job_as_its_message_and_tray_error() {
        // T-007 Acceptance (indicator, characterization: green today and must stay so
        // when the notifier drain is added): for every `FailureReason::every_reason()`,
        // `job_finished(Failed)` shows exactly that reason's message id and params for
        // 3 s and sets tray Error, whatever the reason (retryable or not). The expected
        // pair is read from the reason's own accessors, so a reason whose message the
        // controller handles apart (a match on a subset) turns it red. Bite: a
        // `Failed` arm that matches only some reasons, tray left at Idle for a
        // non-retryable reason (MicrophoneUnavailable), params dropped.
        for reason in crate::failure::every_reason() {
            let t0 = crate::clock::instant();
            let mut c = RecordingController::<Ctx>::new();
            let f = record(&mut c, t0, ms(1000));
            let at = t0 + ms(2000);
            c.job_finished(f.id(), JobEnd::Failed(reason.clone()), at);
            assert_eq!(
                c.indicator(),
                &IndicatorState {
                    tray: TrayState::Error,
                    overlay: message(reason.message_id(), reason.message_params(), at),
                },
                "{reason:?}"
            );
        }
    }

    #[test]
    fn job_finished_for_unknown_or_repeated_id_changes_nothing() {
        // An unknown id changes nothing (not even tray Error); a repeated id cannot
        // underflow the queue and hide a later job. Bite: a decrementing counter
        // (the repeat hides job c's Processing), Delivered for an unknown id
        // clearing Error.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let a = record(&mut c, t0, ms(1000)).id();
        c.job_finished(
            a,
            JobEnd::Failed(FailureReason::Timeout {
                origin: TimeoutOrigin::Server,
            }),
            t0 + ms(2000),
        );
        c.tick(t0 + ms(5000));
        let before = c.indicator().clone();
        assert_eq!(before.tray, TrayState::Error);
        c.job_finished(a, JobEnd::Delivered { notice: None }, t0 + ms(5100));
        assert_eq!(c.indicator(), &before, "repeated id");

        let b = record(&mut c, t0 + ms(6000), ms(1000)).id();
        c.job_finished(b, JobEnd::Delivered { notice: None }, t0 + ms(8000));
        c.job_finished(b, JobEnd::Delivered { notice: None }, t0 + ms(8100));
        let d = record(&mut c, t0 + ms(9000), ms(1000)).id();
        c.job_finished(b, JobEnd::Notice(NOTICE), t0 + ms(10_100));
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Idle,
                overlay: OverlayState::Processing,
            },
            "job d still queued after repeats for b"
        );
        c.job_finished(d, JobEnd::Delivered { notice: None }, t0 + ms(11_000));
        assert_eq!(c.indicator(), &idle());
    }

    // ---- AC3: failure branch ----------------------------------------------------

    #[test]
    fn release_without_press_is_ignored_and_leaves_controller_usable() {
        // A stray release (key released after a gate refusal, or twice) is Ignored,
        // never panics, shows nothing, and the next press/release still works.
        // Bite: a release that stamps a phantom recording, or that panics.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        assert!(matches!(c.release(t0), Release::Ignored));
        assert_eq!(c.indicator(), &idle());
        let f = record(&mut c, t0 + ms(100), ms(800));
        assert_eq!(f.started_at(), t0 + ms(100));
    }

    #[test]
    fn second_press_while_recording_is_ignored_as_auto_repeat() {
        // data-model.md:53: a press while recording is hotkey auto-repeat. Still
        // one recording, with the first press's context and instant; one ticket
        // after release. Bite: a second press restarting the recording (new id,
        // later started_at, the hold measured from the repeat -> discarded) or
        // ending it.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let id = start(&mut c, t0, "first");
        for k in 1..=5u64 {
            assert_eq!(
                c.press(t0 + ms(30 * k), "repeat"),
                Press::Ignored,
                "repeat {k}"
            );
        }
        assert_eq!(c.indicator().overlay, OverlayState::Recording);
        // 310 ms after the first press, 160 ms after the last repeat.
        let ticket = stop(&mut c, t0 + ms(310));
        assert_eq!(ticket.id(), id);
        let f = match c.finish(ticket, Ok(audio()), t0 + ms(320)) {
            Ok(f) => f,
            Err(e) => panic!("finish: {e:?}"),
        };
        assert_eq!(f.id(), id);
        assert_eq!(*f.ctx(), "first");
        assert_eq!(f.started_at(), t0);
        assert!(matches!(c.release(t0 + ms(400)), Release::Ignored));
    }

    #[test]
    fn capture_failed_on_live_id_gives_microphone_unavailable_and_idle() {
        // data-model "Idle --press [device fails]--> Idle + failure": for the live
        // id the controller goes idle with MicrophoneUnavailable{cause}; no job is
        // queued, the later key release is Ignored, and the next press starts a new
        // recording. Indicator (core-traits.md:171): tray Error, overlay
        // failure.microphone_unavailable with reason = mic_reason.access_denied
        // until the failure instant + 3 s, and the timer at that instant. Bite:
        // capture_failed returning None for the live id, the controller left
        // Recording, a job counted, `self.fail(&reason, at)` deleted from
        // capture_failed (indicator Idle/Hidden, no deadline), a wrong reason param
        // or `until` taken from the press instant.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let id = start(&mut c, t0, "w");
        let tf = t0 + ms(20);
        let got = c.capture_failed(id, CaptureError::AccessDenied, tf);
        assert_eq!(
            got,
            Some(FailureReason::MicrophoneUnavailable {
                cause: MicCause::AccessDenied,
            })
        );
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Error,
                overlay: mic_message("mic_reason.access_denied", tf),
            },
            "after capture_failed"
        );
        assert_eq!(
            c.next_deadline(),
            Some(tf + Duration::from_secs(3)),
            "timer at the message expiry"
        );
        assert!(matches!(c.release(t0 + ms(800)), Release::Ignored));
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Error,
                overlay: mic_message("mic_reason.access_denied", tf),
            },
            "the stray release changes nothing"
        );
        let next = start(&mut c, t0 + ms(1000), "w");
        assert_ne!(next, id);
    }

    #[test]
    fn capture_error_maps_to_closed_mic_cause_without_os_text() {
        // core-traits CaptureError -> messages.md mic_reason set; the OS text of
        // Other never reaches the reason (P-009). Bite: DeviceBusy -> Other, a
        // reason carrying the OS string.
        let os_text = "0x88890004 example-os-text-canary";
        let rows = [
            (CaptureError::NoDevice, MicCause::NoDevice),
            (CaptureError::AccessDenied, MicCause::AccessDenied),
            (CaptureError::DeviceBusy, MicCause::Busy),
            (CaptureError::Other(os_text.to_string()), MicCause::Other),
        ];
        for (err, cause) in rows {
            let t0 = crate::clock::instant();
            let mut c = RecordingController::<Ctx>::new();
            let id = start(&mut c, t0, "w");
            let got = c.capture_failed(id, err.clone(), t0 + ms(10));
            assert_eq!(
                got,
                Some(FailureReason::MicrophoneUnavailable { cause }),
                "{err:?}"
            );
            if let Some(r) = got {
                assert!(
                    !format!("{r:?} {r}").contains("canary"),
                    "{err:?}: OS text leaked into {r:?}"
                );
            }
        }
    }

    #[test]
    fn capture_failed_with_stale_id_returns_none_and_changes_nothing() {
        // A late capture error for an earlier recording must not end the live one.
        // Bite: capture_failed ignoring the id.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let old = record(&mut c, t0, ms(500)).id();
        c.job_finished(old, JobEnd::Delivered { notice: None }, t0 + ms(600));
        let live = start(&mut c, t0 + ms(1000), "live");
        let before = c.indicator().clone();
        assert_eq!(
            c.capture_failed(old, CaptureError::DeviceBusy, t0 + ms(1100)),
            None
        );
        assert_eq!(c.indicator(), &before);
        let ticket = stop(&mut c, t0 + ms(2000));
        assert_eq!(ticket.id(), live, "the live recording still stops normally");
    }

    #[test]
    fn capture_failed_after_release_is_stale() {
        // Once release returned, the id is no longer live (the ticket owns it).
        // Bite: a capture_failed that still matches the stopped id and reports a
        // second outcome for it.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let id = start(&mut c, t0, "w");
        let ticket = stop(&mut c, t0 + ms(1000));
        assert_eq!(
            c.capture_failed(id, CaptureError::NoDevice, t0 + ms(1001)),
            None
        );
        assert!(c.finish(ticket, Ok(audio()), t0 + ms(1010)).is_ok());
    }

    #[test]
    fn finish_with_capture_error_gives_err_and_no_job() {
        // The stream failed while stopping: Err(MicrophoneUnavailable{cause}), no
        // FinishedRecording, nothing queued; the controller is usable. Bite: an
        // empty FinishedRecording built from an Err, a job counted before the
        // audio is known. Indicator (core-traits.md:171): tray Error, overlay
        // failure.microphone_unavailable with reason = mic_reason.busy until the
        // finish instant + 3 s (not the release instant), timer at that instant.
        // Bite: `self.fail(&reason, at)` deleted from finish's Err arm (indicator
        // Idle/Hidden, no deadline), a wrong reason param, `until` from
        // stopped_at.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        start(&mut c, t0, "w");
        let ticket = stop(&mut c, t0 + ms(1000));
        let tf = t0 + ms(1010);
        match c.finish(ticket, Err(CaptureError::DeviceBusy), tf) {
            Err(r) => assert_eq!(
                r,
                FailureReason::MicrophoneUnavailable {
                    cause: MicCause::Busy,
                }
            ),
            Ok(f) => panic!("expected Err, got {f:?}"),
        }
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Error,
                overlay: mic_message("mic_reason.busy", tf),
            },
            "after finish(Err): no job, the failure shown"
        );
        assert_eq!(
            c.next_deadline(),
            Some(tf + Duration::from_secs(3)),
            "timer at the message expiry"
        );
        let f = record(&mut c, t0 + ms(2000), ms(500));
        assert_eq!(f.end(), RecordingEnd::Released);
    }

    #[test]
    fn finish_err_while_next_recording_is_live_keeps_recording_then_tray_error() {
        // FR-029 makes this order possible: A released, B pressed, then A's stream
        // fails while stopping. The failure must not pre-empt the live recording
        // (tray and overlay stay Recording, by the two priority orders); the press
        // came before the failure, so it does not drop this message
        // (core-traits.md:173 drops a message only on press). After B's release
        // the tray is Error, and the message shows for what is left of its 3 s
        // (until = A's failure instant + 3 s); at that instant it expires and tray
        // Error stays. Bite: `self.fail(&reason, at)` deleted from finish's Err arm
        // (tray Idle after B's release), Error checked before Recording (tray
        // Error during B), Message over Recording, B's live state ended by A's
        // failure, `until` restarted at B's release.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let a = start(&mut c, t0, "a");
        let ticket_a = stop(&mut c, t0 + ms(1000));
        let b = start(&mut c, t0 + ms(1100), "b");
        assert_ne!(a, b);
        let tf = t0 + ms(1200);
        match c.finish(ticket_a, Err(CaptureError::NoDevice), tf) {
            Err(r) => assert_eq!(
                r,
                FailureReason::MicrophoneUnavailable {
                    cause: MicCause::NoDevice,
                }
            ),
            Ok(f) => panic!("expected Err, got {f:?}"),
        }
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Recording,
                overlay: OverlayState::Recording,
            },
            "B still recording after A's capture failed"
        );

        // B is released inside the message's 3 s and stops normally.
        let ticket_b = stop(&mut c, t0 + ms(2000));
        assert_eq!(ticket_b.id(), b, "A's failure did not end B");
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Error,
                overlay: mic_message("mic_reason.no_device", tf),
            },
            "after B's release"
        );
        assert_eq!(c.next_deadline(), Some(tf + Duration::from_secs(3)));

        c.tick(tf + Duration::from_secs(3));
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Error,
                overlay: OverlayState::Hidden,
            },
            "message expired, tray Error stays"
        );
        assert_eq!(c.next_deadline(), None);

        let fb = match c.finish(ticket_b, Ok(audio()), tf + ms(3100)) {
            Ok(f) => f,
            Err(e) => panic!("finish b: {e:?}"),
        };
        assert_eq!(fb.id(), b);
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Error,
                overlay: OverlayState::Processing,
            },
            "B's job queued, Error until a delivery"
        );
    }

    #[test]
    fn release_stamped_before_press_is_a_zero_hold_and_discarded() {
        // Instants come from two threads; a release stamped earlier than its press
        // counts as a 0 s hold (saturating), is discarded, never panics. Bite:
        // `at - started_at` / `duration_since` panicking or wrapping into a long
        // hold that is kept.
        let t0 = crate::clock::instant() + Duration::from_secs(10);
        let mut c = RecordingController::<Ctx>::new();
        let id = start(&mut c, t0, "w");
        match c.release(t0 - ms(50)) {
            Release::Discarded { id: got, held } => {
                assert_eq!(got, id);
                assert_eq!(held, Duration::ZERO);
            }
            other => panic!("expected Discarded, got {other:?}"),
        }
        assert_eq!(c.indicator(), &idle());
    }

    #[test]
    fn release_end_is_too_short_for_a_discard_and_released_for_a_stop() {
        // The `end` T-006 puts into `RecordingEnded` comes from core for every
        // release outcome (data-model "Recording": a hold under 0.3 s ends
        // `TooShort`). Bite: `TooShort` produced nowhere, `Stop`'s end differing
        // from the finished recording's, or an end for an ignored release.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        assert_eq!(c.release(t0).end(), None, "release without press");

        start(&mut c, t0, "short");
        let short = c.release(t0 + ms(299));
        assert!(matches!(short, Release::Discarded { .. }), "{short:?}");
        assert_eq!(short.end(), Some(RecordingEnd::TooShort));

        start(&mut c, t0 + ms(1000), "kept");
        let kept = c.release(t0 + ms(1300));
        assert_eq!(kept.end(), Some(RecordingEnd::Released));
        let Release::Stop(ticket) = kept else {
            panic!("expected Stop, got {kept:?}");
        };
        match c.finish(ticket, Ok(audio()), t0 + ms(1400)) {
            Ok(f) => assert_eq!(f.end(), RecordingEnd::Released),
            Err(e) => panic!("finish: {e:?}"),
        }
    }

    // ---- T-051: hotkey registration, notice, live id ------------------------------

    #[test]
    fn failed_hotkey_registration_is_tray_hotkey_error_above_every_state_until_registered() {
        // T-051 row 20 (FR-011/FR-028; data-model "IndicatorState": HotkeyError >
        // Recording > Error > Idle, cleared only by a successful registration).
        // registration(false) shows HotkeyError while idle, while recording (the
        // overlay still says Recording) and over tray Error; it survives a
        // Delivered job, the tray menu and a tick; registration(true) brings back
        // the tray the other inputs give. Bite: the hard-coded `hotkey_error:
        // false` in `refresh` kept, the flag cleared by a delivery, by
        // `tray_menu_opened` or by `tick`, HotkeyError below Recording.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        c.hotkey_registration(false, t0);
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::HotkeyError,
                overlay: OverlayState::Hidden,
            },
            "idle"
        );

        let a = start(&mut c, t0 + ms(100), "a");
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::HotkeyError,
                overlay: OverlayState::Recording,
            },
            "while recording"
        );
        let ticket = stop(&mut c, t0 + ms(1100));
        assert!(c.finish(ticket, Ok(audio()), t0 + ms(1110)).is_ok());
        c.job_finished(
            a,
            JobEnd::Failed(FailureReason::Timeout {
                origin: TimeoutOrigin::Server,
            }),
            t0 + ms(2000),
        );
        assert_eq!(c.indicator().tray, TrayState::HotkeyError, "over Error");

        let b = record(&mut c, t0 + ms(6000), ms(1000)).id();
        c.job_finished(b, JobEnd::Delivered { notice: None }, t0 + ms(8000));
        assert_eq!(
            c.indicator().tray,
            TrayState::HotkeyError,
            "kept through a delivery"
        );
        c.tray_menu_opened(t0 + ms(8100));
        assert_eq!(
            c.indicator().tray,
            TrayState::HotkeyError,
            "kept through the tray menu"
        );
        c.tick(t0 + ms(20_000));
        assert_eq!(
            c.indicator().tray,
            TrayState::HotkeyError,
            "kept through tick"
        );

        c.hotkey_registration(true, t0 + ms(21_000));
        assert_eq!(
            c.indicator(),
            &idle(),
            "cleared by a successful registration"
        );
    }

    #[test]
    fn successful_registration_clears_only_hotkey_error() {
        // T-051 row 20: registration(true) is not a delivery and not the tray
        // menu, so tray Error and its message stay; during a recording the tray
        // goes back to Recording; a repeated true changes nothing. Bite:
        // registration(true) clearing `error`, setting the tray to Idle directly
        // instead of re-deriving it, or dropping the message.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let a = record(&mut c, t0, ms(1000)).id();
        let tf = t0 + ms(2000);
        c.job_finished(
            a,
            JobEnd::Failed(FailureReason::Timeout {
                origin: TimeoutOrigin::Server,
            }),
            tf,
        );
        c.hotkey_registration(false, tf + ms(100));
        assert_eq!(c.indicator().tray, TrayState::HotkeyError);
        c.hotkey_registration(true, tf + ms(200));
        let after_failure = IndicatorState {
            tray: TrayState::Error,
            overlay: message(i18n::FAILURE_TIMEOUT, vec![], tf),
        };
        assert_eq!(c.indicator(), &after_failure, "Error and its message stay");
        c.hotkey_registration(true, tf + ms(300));
        assert_eq!(c.indicator(), &after_failure, "a repeated true is a no-op");

        start(&mut c, t0 + ms(6000), "b");
        c.hotkey_registration(false, t0 + ms(6100));
        assert_eq!(c.indicator().tray, TrayState::HotkeyError);
        c.hotkey_registration(true, t0 + ms(6200));
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Recording,
                overlay: OverlayState::Recording,
            },
            "the live recording shows again"
        );
    }

    #[test]
    fn notice_shows_message_for_3s_and_leaves_the_tray() {
        // T-051 row 21 (T-006 Q8 -> #64): notice(id, at) follows JobEnd::Notice's
        // rule without a job: overlay Message{id, no params, at + 3 s}, the timer
        // at that instant, tray unchanged (Idle stays Idle, Error stays Error),
        // expired by a tick at exactly + 3 s; a later notice replaces an earlier
        // failure message. Bite: tray Error set by a notice, Error cleared by it,
        // no message, `until` not at + 3 s, no deadline.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        c.notice(i18n::NOTICE_CHOOSE_ENGINE, t0);
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Idle,
                overlay: message(i18n::NOTICE_CHOOSE_ENGINE, vec![], t0),
            },
            "idle"
        );
        assert_eq!(c.next_deadline(), Some(t0 + Duration::from_secs(3)));
        c.tick(t0 + ms(2999));
        assert_eq!(
            c.indicator().overlay,
            message(i18n::NOTICE_CHOOSE_ENGINE, vec![], t0),
            "tick before expiry"
        );
        c.tick(t0 + ms(3000));
        assert_eq!(c.indicator(), &idle(), "expired at exactly 3 s");
        assert_eq!(c.next_deadline(), None);

        let a = record(&mut c, t0 + ms(4000), ms(1000)).id();
        c.job_finished(
            a,
            JobEnd::Failed(FailureReason::Timeout {
                origin: TimeoutOrigin::Server,
            }),
            t0 + ms(6000),
        );
        let tn = t0 + ms(7000);
        c.notice(i18n::NOTICE_CHOOSE_ENGINE, tn);
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Error,
                overlay: message(i18n::NOTICE_CHOOSE_ENGINE, vec![], tn),
            },
            "replaces the failure message, tray Error kept"
        );
        assert_eq!(c.next_deadline(), Some(tn + Duration::from_secs(3)));
    }

    #[test]
    fn notice_raised_while_recording_shows_after_release_for_the_rest_of_its_3s() {
        // T-051 row 21: the module rule for a message raised during a live
        // recording holds for a notice: hidden behind Recording, shown after the
        // release until its own `until` (not restarted at the release), and not
        // shown at all once its 3 s passed during the recording. Bite: `until`
        // restarted at release, the notice shown over Recording, the notice
        // dropped by the release, an expired notice shown.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        start(&mut c, t0, "w");
        let tn = t0 + ms(100);
        c.notice(NOTICE, tn);
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Recording,
                overlay: OverlayState::Recording,
            },
            "hidden behind the recording"
        );
        assert!(matches!(c.release(t0 + ms(200)), Release::Discarded { .. }));
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Idle,
                overlay: message(NOTICE, vec![], tn),
            },
            "shown after the release until the notice instant + 3 s"
        );
        assert_eq!(c.next_deadline(), Some(tn + Duration::from_secs(3)));

        start(&mut c, t0 + ms(10_000), "w");
        c.notice(NOTICE, t0 + ms(10_100));
        let _ticket = stop(&mut c, t0 + ms(13_100));
        assert_eq!(
            c.indicator(),
            &idle(),
            "its 3 s passed during the recording"
        );
        assert_eq!(c.next_deadline(), None);
    }

    #[test]
    fn press_drops_a_notice_and_it_is_not_reshown() {
        // T-051 row 21: "a press drops it" holds for a notice like for any
        // message. Bite: the notice kept across the press and shown again after a
        // short (discarded) hold that ends within its 3 s.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        c.notice(NOTICE, t0);
        start(&mut c, t0 + ms(500), "w");
        assert_eq!(c.indicator().overlay, OverlayState::Recording);
        assert!(matches!(c.release(t0 + ms(600)), Release::Discarded { .. }));
        assert_eq!(c.indicator(), &idle());
        assert_eq!(c.next_deadline(), None);
    }

    #[test]
    fn live_id_is_the_recording_on_and_none_otherwise() {
        // T-051 (P-010): the session asks the controller whether a recording is
        // on instead of keeping a second flag. None while idle; Some(id) with the
        // id press returned, kept through auto-repeat; None once release returned
        // (Stop and Discard) and after capture_failed. Bite: live_id always None,
        // the next id instead of the live one, Some after the release or after a
        // capture failure.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        assert_eq!(c.live_id(), None, "new controller");
        let a = start(&mut c, t0, "a");
        assert_eq!(c.live_id(), Some(a), "after press");
        assert_eq!(c.press(t0 + ms(30), "repeat"), Press::Ignored);
        assert_eq!(c.live_id(), Some(a), "after auto-repeat");
        let _ticket = stop(&mut c, t0 + ms(1000));
        assert_eq!(c.live_id(), None, "after Stop");

        let b = start(&mut c, t0 + ms(1100), "b");
        assert_ne!(a, b);
        assert_eq!(c.live_id(), Some(b));
        assert!(matches!(
            c.release(t0 + ms(1200)),
            Release::Discarded { .. }
        ));
        assert_eq!(c.live_id(), None, "after Discard");

        let d = start(&mut c, t0 + ms(2000), "d");
        assert_eq!(c.live_id(), Some(d));
        assert!(c
            .capture_failed(d, CaptureError::AccessDenied, t0 + ms(2010))
            .is_some());
        assert_eq!(c.live_id(), None, "after capture_failed");
    }

    // ---- T-009: toggle mode, the 10-minute maximum, Esc cancel ---------------------
    //
    // Pinned API (docs/tasks/T-009.md ## Tests): `press_with_mode(at, mode, ctx) ->
    // PressOutcome<C>` (`Start(id)` | `Stop(StopTicket)` | `Ignored`; the mode of the
    // press that started the recording governs it), `release` ignored for a toggle
    // recording, `MAX_LENGTH`, `tick(at) -> Option<StopTicket<C>>`, `next_deadline =
    // min(message, started_at + MAX_LENGTH)`, `cancel(at) -> Option<RecordingId>`,
    // `StopTicket::{end, held}`, `RecordingEnd::{Toggled, MaxLength, Cancelled}`,
    // `i18n::NOTICE_MAX_LENGTH`. Every instant is supplied by the test.

    use crate::settings::Mode;

    /// 10 minutes, spelled here from decision #1 (OQ-04), not taken from the code.
    const TEN_MIN: Duration = Duration::from_secs(600);

    fn start_in(
        c: &mut RecordingController<Ctx>,
        at: Instant,
        mode: Mode,
        ctx: Ctx,
    ) -> RecordingId {
        match c.press_with_mode(at, mode, ctx) {
            PressOutcome::Start(id) => id,
            other => panic!("press from idle ({mode:?}): expected Start, got {other:?}"),
        }
    }

    fn finish_ok(
        c: &mut RecordingController<Ctx>,
        ticket: StopTicket<Ctx>,
        at: Instant,
    ) -> FinishedRecording<Ctx> {
        match c.finish(ticket, Ok(audio()), at) {
            Ok(f) => f,
            Err(e) => panic!("finish failed: {e:?}"),
        }
    }

    fn recording() -> IndicatorState {
        IndicatorState {
            tray: TrayState::Recording,
            overlay: OverlayState::Recording,
        }
    }

    #[test]
    fn toggle_press_press_gives_one_finished_recording_toggled() {
        // FR-03, data-model "Recording --press (toggle)--> Idle -> job (Toggled)": in
        // toggle mode the second press ends the recording with a StopTicket (end
        // Toggled, held = the time between the presses); the FinishedRecording
        // carries the first press's ctx and instant and the second press's instant.
        // The controller is idle at once: the release that follows is Ignored and a
        // third press starts a new recording. Bite: a press while live Ignored in
        // toggle mode too (no ticket), end Released, the second press's ctx kept, the
        // recording left live after the stop, stopped_at taken from finish.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let id = start_in(&mut c, t0, Mode::Toggle, "start-window");
        assert_eq!(c.indicator(), &recording(), "after the first press");
        let ticket = match c.press_with_mode(t0 + ms(10_000), Mode::Toggle, "second") {
            PressOutcome::Stop(t) => t,
            other => panic!("second toggle press: expected Stop, got {other:?}"),
        };
        assert_eq!(ticket.id(), id);
        assert_eq!(ticket.end(), RecordingEnd::Toggled);
        assert_eq!(ticket.held(), ms(10_000));
        assert_eq!(c.live_id(), None, "idle once the stopping press returned");
        assert_eq!(c.indicator().tray, TrayState::Idle);
        assert!(
            matches!(c.release(t0 + ms(10_080)), Release::Ignored),
            "the release of the stopping press must do nothing"
        );
        let f = finish_ok(&mut c, ticket, t0 + ms(10_100));
        assert_eq!(f.id(), id);
        assert_eq!(f.end(), RecordingEnd::Toggled);
        assert_eq!(*f.ctx(), "start-window");
        assert_eq!(f.started_at(), t0);
        assert_eq!(f.stopped_at(), t0 + ms(10_000));
        assert_eq!(f.audio(), &audio());
        assert_eq!(c.indicator().overlay, OverlayState::Processing);

        let next = start_in(&mut c, t0 + ms(12_000), Mode::Toggle, "next");
        assert_ne!(next, id, "a third press starts a new recording");
    }

    #[test]
    fn toggle_release_is_ignored_and_has_no_min_hold() {
        // data-model "min hold: hold mode only": a toggle recording ignores every
        // release (the recording stays on, overlay Recording), and a press 120 ms after
        // the start still gives a ticket (Toggled, held 120 ms; no TooShort discard).
        // Bite: release handled as in hold mode (Stop or Discarded), MIN_HOLD applied
        // to a toggle stop.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let id = start_in(&mut c, t0, Mode::Toggle, "w");
        for at in [t0, t0 + ms(50), t0 + ms(100)] {
            assert!(
                matches!(c.release(at), Release::Ignored),
                "a release during a toggle recording must be Ignored"
            );
            assert_eq!(c.live_id(), Some(id), "still recording after a release");
            assert_eq!(c.indicator(), &recording());
        }
        let ticket = match c.press_with_mode(t0 + ms(120), Mode::Toggle, "second") {
            PressOutcome::Stop(t) => t,
            other => panic!("expected Stop for a 120 ms toggle recording, got {other:?}"),
        };
        assert_eq!(ticket.end(), RecordingEnd::Toggled);
        assert_eq!(ticket.held(), ms(120));
        let f = finish_ok(&mut c, ticket, t0 + ms(130));
        assert_eq!(f.end(), RecordingEnd::Toggled);
        assert_eq!(f.stopped_at(), t0 + ms(120));
    }

    #[test]
    fn mode_of_the_starting_press_governs_the_recording() {
        // P-013: the mode is taken at the press that starts a recording; a later
        // press's mode does not change it. A hold recording ignores a press made
        // "in toggle mode" (auto-repeat) and ends at its release (Released, MIN_HOLD
        // still applies: 299 ms is discarded); a toggle recording is stopped by a press
        // made "in hold mode". Bite: the mode read from the latest press (the hold
        // recording stopped by the press, the toggle one ignoring it), no MIN_HOLD for
        // press_with_mode(Hold).
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();

        let a = start_in(&mut c, t0, Mode::Hold, "hold");
        assert!(
            matches!(
                c.press_with_mode(t0 + ms(30), Mode::Toggle, "repeat"),
                PressOutcome::Ignored
            ),
            "a press during a hold recording is auto-repeat, whatever its mode"
        );
        assert_eq!(c.live_id(), Some(a));
        let ticket = stop(&mut c, t0 + ms(1000));
        assert_eq!(ticket.end(), RecordingEnd::Released);
        assert_eq!(ticket.held(), ms(1000));
        let _ = finish_ok(&mut c, ticket, t0 + ms(1010));

        let b = start_in(&mut c, t0 + ms(2000), Mode::Hold, "short");
        match c.release(t0 + ms(2299)) {
            Release::Discarded { id, held } => {
                assert_eq!(id, b);
                assert_eq!(held, ms(299));
            }
            other => panic!("a 299 ms hold must be Discarded, got {other:?}"),
        }

        let d = start_in(&mut c, t0 + ms(3000), Mode::Toggle, "toggle");
        assert!(matches!(c.release(t0 + ms(3050)), Release::Ignored));
        match c.press_with_mode(t0 + ms(5000), Mode::Hold, "after a save to hold") {
            PressOutcome::Stop(t) => {
                assert_eq!(t.id(), d);
                assert_eq!(t.end(), RecordingEnd::Toggled);
            }
            other => panic!("the toggle recording must stop at the press, got {other:?}"),
        }
    }

    #[test]
    fn max_length_stops_at_exactly_10_min_in_both_modes_with_notice_max_length() {
        // T-009 Acceptance failure branch (FR-03, decision #1, data-model "Recording
        // --10 min--> Idle -> job (MaxLength) + notice"): in both modes the timer
        // deadline is started_at + 10 min; a tick 1 ms before changes nothing; the tick
        // at exactly 10 min ends the recording with a ticket (end MaxLength, held 10
        // min), shows notice.max_length for 3 s with the tray unchanged (no Error); the
        // job is queued by finish (the message wins over Processing until it expires);
        // the user's later release does nothing. Bite: no max-length deadline, `>`
        // instead of `>=`, the stop 1 ms early, only one mode limited, end Released,
        // the notice missing or shown as a failure (tray Error), no ticket (nothing
        // processed), the recording left live after the stop.
        assert_eq!(
            MAX_LENGTH, TEN_MIN,
            "MAX_LENGTH is decision #1's 10 minutes"
        );
        assert_eq!(
            serde_json::to_value(i18n::NOTICE_MAX_LENGTH).ok(),
            Some(serde_json::Value::String("notice.max_length".to_string())),
            "the catalog id of contracts/messages.md"
        );
        for mode in [Mode::Hold, Mode::Toggle] {
            let t0 = crate::clock::instant();
            let mut c = RecordingController::<Ctx>::new();
            let id = start_in(&mut c, t0, mode, "w");
            if mode == Mode::Toggle {
                assert!(matches!(c.release(t0 + ms(80)), Release::Ignored));
            }
            assert_eq!(c.next_deadline(), Some(t0 + TEN_MIN), "{mode:?}: deadline");

            assert!(
                c.tick(t0 + TEN_MIN - ms(1)).is_none(),
                "{mode:?}: a tick 1 ms before 10 min must not stop"
            );
            assert_eq!(
                c.live_id(),
                Some(id),
                "{mode:?}: still recording at 9:59.999"
            );
            assert_eq!(c.indicator(), &recording(), "{mode:?}");

            let at = t0 + TEN_MIN;
            let Some(ticket) = c.tick(at) else {
                panic!("{mode:?}: the tick at exactly 10 min gave no StopTicket");
            };
            assert_eq!(ticket.id(), id, "{mode:?}");
            assert_eq!(ticket.end(), RecordingEnd::MaxLength, "{mode:?}");
            assert_eq!(ticket.held(), TEN_MIN, "{mode:?}");
            assert_eq!(
                c.live_id(),
                None,
                "{mode:?}: idle after the max-length stop"
            );
            assert_eq!(
                c.indicator(),
                &IndicatorState {
                    tray: TrayState::Idle,
                    overlay: message(i18n::NOTICE_MAX_LENGTH, vec![], at),
                },
                "{mode:?}: notice.max_length for 3 s, tray not Error"
            );
            assert_eq!(
                c.next_deadline(),
                Some(at + Duration::from_secs(3)),
                "{mode:?}"
            );

            assert!(
                matches!(c.release(at + ms(500)), Release::Ignored),
                "{mode:?}: the release after a max-length stop must do nothing"
            );
            let f = finish_ok(&mut c, ticket, at + ms(600));
            assert_eq!(f.end(), RecordingEnd::MaxLength, "{mode:?}");
            assert_eq!(f.started_at(), t0, "{mode:?}");
            assert_eq!(f.stopped_at(), at, "{mode:?}");
            assert_eq!(
                c.indicator().overlay,
                message(i18n::NOTICE_MAX_LENGTH, vec![], at),
                "{mode:?}: the notice wins over Processing"
            );
            assert!(
                c.tick(at + Duration::from_secs(3)).is_none(),
                "{mode:?}: no second stop"
            );
            assert_eq!(
                c.indicator(),
                &IndicatorState {
                    tray: TrayState::Idle,
                    overlay: OverlayState::Processing,
                },
                "{mode:?}: the queued job shows once the notice expired"
            );
            assert_eq!(c.next_deadline(), None, "{mode:?}: no timer left");
        }
    }

    #[test]
    fn next_deadline_is_the_earlier_of_the_message_and_the_max_length() {
        // The timer must wake for whichever comes first. A failure of the previous job
        // raised 10 ms into the next recording expires at +3.01 s, before that
        // recording's 10 min: next_deadline is the message's expiry, its tick stops
        // nothing, and then next_deadline is the max length. Bite: next_deadline only
        // the message (the 10-min stop never scheduled while a message is pending) or
        // only the max length (the message expiry delayed by up to 10 min), a message
        // tick stopping the recording.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let a = record(&mut c, t0, ms(1000)).id();
        let t1 = t0 + ms(2000);
        let b = start_in(&mut c, t1, Mode::Hold, "b");
        c.job_finished(
            a,
            JobEnd::Failed(FailureReason::Timeout {
                origin: TimeoutOrigin::Server,
            }),
            t1 + ms(10),
        );
        assert_eq!(c.next_deadline(), Some(t1 + ms(3010)), "the message first");
        assert!(
            c.tick(t1 + ms(3010)).is_none(),
            "the message tick stops nothing"
        );
        assert_eq!(c.live_id(), Some(b));
        assert_eq!(c.next_deadline(), Some(t1 + TEN_MIN), "then the max length");
    }

    #[test]
    fn esc_cancels_live_recording_and_its_later_release_is_ignored() {
        // FR-22, data-model "Recording --Esc--> Idle (Cancelled; nothing sent; a later
        // hold release does nothing)", in both modes: cancel returns the live id, the
        // controller is idle with no ticket, no job (overlay Hidden, not Processing), no
        // message and no timer (the max-length deadline is gone); the later release and
        // a tick at 10 min do nothing; a second cancel returns None; the next press
        // starts a new recording. Bite: cancel leaving the recording live (the release
        // then stops it), a job queued for it, a message shown, the 10-min deadline
        // kept (a later stop of a cancelled recording).
        for mode in [Mode::Hold, Mode::Toggle] {
            let t0 = crate::clock::instant();
            let mut c = RecordingController::<Ctx>::new();
            let id = start_in(&mut c, t0, mode, "w");
            assert_eq!(c.cancel(t0 + ms(2000)), Some(id), "{mode:?}");
            assert_eq!(c.live_id(), None, "{mode:?}: idle after Esc");
            assert_eq!(
                c.indicator(),
                &idle(),
                "{mode:?}: indicator off, no message"
            );
            assert_eq!(c.next_deadline(), None, "{mode:?}: no timer after Esc");
            assert!(
                matches!(c.release(t0 + ms(2500)), Release::Ignored),
                "{mode:?}: the release after Esc must do nothing"
            );
            assert!(
                c.tick(t0 + TEN_MIN).is_none(),
                "{mode:?}: no max-length stop"
            );
            assert_eq!(c.cancel(t0 + ms(3000)), None, "{mode:?}: second Esc");
            assert_eq!(c.indicator(), &idle(), "{mode:?}");
            let next = start_in(&mut c, t0 + ms(4000), mode, "next");
            assert_ne!(next, id, "{mode:?}: a new recording after Esc");
        }
    }

    #[test]
    fn esc_cancels_only_the_live_recording_not_a_queued_job() {
        // Esc discards the recording that is on; a job already queued for the previous
        // recording goes on (overlay back to Processing, the job still finishes). Bite:
        // cancel clearing the queue (overlay Hidden, the job_finished ignored).
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let a = record(&mut c, t0, ms(1000)).id();
        let b = start_in(&mut c, t0 + ms(1500), Mode::Hold, "b");
        assert_eq!(c.cancel(t0 + ms(2500)), Some(b));
        assert_eq!(
            c.indicator(),
            &IndicatorState {
                tray: TrayState::Idle,
                overlay: OverlayState::Processing,
            }
        );
        c.job_finished(a, JobEnd::Delivered { notice: None }, t0 + ms(3000));
        assert_eq!(c.indicator(), &idle());
    }

    #[test]
    fn esc_while_idle_is_ignored() {
        // Esc with no recording on (idle, a message showing, a stop in flight) returns
        // None and changes nothing: the message stays, the ticket still finishes into a
        // job. Bite: cancel dropping the message, cancel marking the stopped recording
        // so its finish queues nothing.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        assert_eq!(c.cancel(t0), None);
        assert_eq!(c.indicator(), &idle());

        c.notice(NOTICE, t0 + ms(100));
        assert_eq!(c.cancel(t0 + ms(200)), None);
        assert_eq!(c.indicator().overlay, message(NOTICE, vec![], t0 + ms(100)));

        let t1 = t0 + ms(5000);
        start(&mut c, t1, "w");
        let ticket = stop(&mut c, t1 + ms(1000));
        assert_eq!(c.cancel(t1 + ms(1001)), None, "Esc during a stop in flight");
        let f = finish_ok(&mut c, ticket, t1 + ms(1010));
        assert_eq!(f.end(), RecordingEnd::Released);
        assert_eq!(c.indicator().overlay, OverlayState::Processing);
    }

    #[test]
    fn after_a_max_length_stop_the_next_toggle_press_starts_a_new_recording() {
        // OQ-21 (2), proceeding on the spec: after a max-length stop the controller is
        // idle, so the user's toggle press meant as "stop" at 10:05 starts a fresh
        // recording (the notice is the only cue). Bite: a press swallowed after a
        // max-length stop (an ignore window the owner did not choose).
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let a = start_in(&mut c, t0, Mode::Toggle, "a");
        let Some(ticket) = c.tick(t0 + TEN_MIN) else {
            panic!("the 10-min stop");
        };
        let _ = finish_ok(&mut c, ticket, t0 + TEN_MIN + ms(10));
        match c.press_with_mode(t0 + TEN_MIN + ms(5000), Mode::Toggle, "b") {
            PressOutcome::Start(b) => assert_ne!(a, b),
            other => panic!("expected a new recording, got {other:?}"),
        }
    }

    // ---- T-012: device loss (FR-27, spec 001 FR-031) ------------------------------
    //
    // Pinned API (docs/tasks/T-012.md `## Tests`): `RecordingEnd::DeviceLost` and
    // `RecordingController::device_lost(id, at) -> Option<StopTicket<C>>`, the
    // controller input of the one stop path for a capture that ended on its own.

    #[test]
    fn device_lost_ends_the_live_recording_with_a_ticket_in_either_mode() {
        // T-012 invariant (3): a loss for the live id ends the recording in either
        // mode with a ticket (end DeviceLost, held = loss instant - press instant,
        // stopped_at = the loss instant), the controller is idle at once (tray Idle,
        // no Esc to claim), and the audio goes on to a job (`finish` -> Processing).
        // A hold's later release and a toggle's later press then find no recording:
        // the release is Ignored, the press starts a new one. Bite: device_lost as a
        // cancel (no ticket), end Released/Toggled, the recording left live, held
        // measured to finish's instant.
        for mode in [Mode::Hold, Mode::Toggle] {
            let t0 = crate::clock::instant();
            let mut c = RecordingController::<Ctx>::new();
            let id = start_in(&mut c, t0, mode, "start-window");
            let Some(ticket) = c.device_lost(id, t0 + ms(5000)) else {
                panic!("{mode:?}: no ticket for the live recording's loss");
            };
            assert_eq!(ticket.id(), id, "{mode:?}");
            assert_eq!(ticket.end(), RecordingEnd::DeviceLost, "{mode:?}");
            assert_eq!(ticket.held(), ms(5000), "{mode:?}");
            assert_eq!(c.live_id(), None, "{mode:?}: still live after the loss");
            assert_eq!(c.indicator().tray, TrayState::Idle, "{mode:?}");
            let f = finish_ok(&mut c, ticket, t0 + ms(5020));
            assert_eq!(f.end(), RecordingEnd::DeviceLost, "{mode:?}");
            assert_eq!(f.stopped_at(), t0 + ms(5000), "{mode:?}");
            assert_eq!(*f.ctx(), "start-window", "{mode:?}");
            assert_eq!(c.indicator().overlay, OverlayState::Processing, "{mode:?}");
            assert!(
                matches!(c.release(t0 + ms(6000)), Release::Ignored),
                "{mode:?}: the release after the loss"
            );
            match c.press_with_mode(t0 + ms(7000), mode, "next") {
                PressOutcome::Start(next) => assert_ne!(next, id, "{mode:?}"),
                other => panic!("{mode:?}: the press after a loss gave {other:?}"),
            }
        }
    }

    #[test]
    fn device_lost_keeps_even_a_very_short_hold() {
        // `## Investigation` implementation notes: "process what was captured" -
        // a loss is not a release, so MIN_HOLD does not apply: 100 ms gives a ticket
        // (the speech gate decides an almost empty one). Bite: the release rule
        // reused (a TooShort discard / `None`).
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let id = start_in(&mut c, t0, Mode::Hold, "w");
        let Some(ticket) = c.device_lost(id, t0 + ms(100)) else {
            panic!("a 100 ms recording's loss gave no ticket");
        };
        assert_eq!(ticket.end(), RecordingEnd::DeviceLost);
        assert_eq!(ticket.held(), ms(100));
        assert!(ms(100) < MIN_HOLD, "premise: shorter than the hold minimum");
    }

    #[test]
    fn device_lost_for_a_stale_id_or_while_idle_changes_nothing() {
        // T-012 invariant (3), "stale ids ignored": a loss reported by the capture
        // of an earlier recording (its sink outlives it) must not end the next one,
        // and a loss while idle does nothing. Bite: a loss that ends whatever is
        // live (no id check), a loss while idle that changes the indicator.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        let a = start_in(&mut c, t0, Mode::Hold, "a");
        let ticket = stop(&mut c, t0 + ms(1000));
        let _ = finish_ok(&mut c, ticket, t0 + ms(1010));
        let before = c.indicator().clone();
        assert!(c.device_lost(a, t0 + ms(1500)).is_none(), "loss while idle");
        assert_eq!(
            c.indicator(),
            &before,
            "a loss while idle changed the indicator"
        );

        let b = start_in(&mut c, t0 + ms(2000), Mode::Toggle, "b");
        assert!(
            c.device_lost(a, t0 + ms(2500)).is_none(),
            "the stale loss of A ended B"
        );
        assert_eq!(c.live_id(), Some(b), "B must still be on");
        assert_eq!(c.indicator(), &recording());
        assert!(c.device_lost(b, t0 + ms(3000)).is_some());
        assert!(
            c.device_lost(b, t0 + ms(3001)).is_none(),
            "a second loss for the same recording gave a second ticket"
        );
    }

    // ---- T-010: suspend (FR-26, spec 001 edge case "sleep while recording") --------
    //
    // Pinned API (docs/tasks/T-010.md analysis seam): `RecordingEnd::Suspended` and
    // `RecordingController::suspend(at) -> Option<StopTicket<C>>`, next to
    // `device_lost`: it ends the live recording, whatever its id, with no MIN_HOLD
    // check. The instant is the shell's (no clock read in the controller).

    #[test]
    fn suspend_ends_the_live_recording_with_a_ticket_in_either_mode() {
        // T-010 invariant (3): a suspend ends a live recording in either mode with a
        // ticket (end Suspended, held = suspend instant - press instant, stopped_at =
        // the suspend instant), the controller is idle at once (tray Idle, no Esc to
        // claim), and the audio goes on to a job (`finish` -> Processing). A hold's
        // later release and a toggle's later press then find no recording: the
        // release is Ignored, the press starts a new one. Bite: suspend as a cancel
        // (no ticket), end Released/Toggled/DeviceLost, the recording left live,
        // held measured to finish's instant, the ctx not carried.
        for mode in [Mode::Hold, Mode::Toggle] {
            let t0 = crate::clock::instant();
            let mut c = RecordingController::<Ctx>::new();
            let id = start_in(&mut c, t0, mode, "start-window");
            let Some(ticket) = c.suspend(t0 + ms(2000)) else {
                panic!("{mode:?}: no ticket for the live recording at suspend");
            };
            assert_eq!(ticket.id(), id, "{mode:?}");
            assert_eq!(ticket.end(), RecordingEnd::Suspended, "{mode:?}");
            assert_eq!(ticket.held(), ms(2000), "{mode:?}");
            assert_eq!(c.live_id(), None, "{mode:?}: still live after the suspend");
            assert_eq!(c.indicator().tray, TrayState::Idle, "{mode:?}");
            let f = finish_ok(&mut c, ticket, t0 + ms(2020));
            assert_eq!(f.id(), id, "{mode:?}");
            assert_eq!(f.end(), RecordingEnd::Suspended, "{mode:?}");
            assert_eq!(f.started_at(), t0, "{mode:?}");
            assert_eq!(f.stopped_at(), t0 + ms(2000), "{mode:?}");
            assert_eq!(*f.ctx(), "start-window", "{mode:?}");
            assert_eq!(f.audio(), &audio(), "{mode:?}");
            assert_eq!(c.indicator().overlay, OverlayState::Processing, "{mode:?}");
            assert!(
                matches!(c.release(t0 + ms(3000)), Release::Ignored),
                "{mode:?}: the release after the suspend"
            );
            match c.press_with_mode(t0 + ms(4000), mode, "next") {
                PressOutcome::Start(next) => assert_ne!(next, id, "{mode:?}"),
                other => panic!("{mode:?}: the press after a suspend gave {other:?}"),
            }
        }
    }

    #[test]
    fn suspend_keeps_a_hold_shorter_than_min_hold() {
        // T-010 Acceptance "with no 0.3 s discard": a suspend is not a release, so
        // MIN_HOLD does not apply. A hold suspended 100 ms after its press, and one
        // suspended at the press instant itself, each give a ticket (Suspended, held
        // 100 / 0 ms), never a TooShort discard. Bite: the release rule reused
        // (`held < MIN_HOLD` -> None), suspend implemented as `release(at)`.
        assert!(ms(100) < MIN_HOLD, "premise: shorter than the hold minimum");
        for held in [100u64, 0] {
            let t0 = crate::clock::instant();
            let mut c = RecordingController::<Ctx>::new();
            let id = start_in(&mut c, t0, Mode::Hold, "w");
            let Some(ticket) = c.suspend(t0 + ms(held)) else {
                panic!("a {held} ms hold at suspend gave no ticket (MIN_HOLD applied)");
            };
            assert_eq!(ticket.id(), id, "{held} ms");
            assert_eq!(ticket.end(), RecordingEnd::Suspended, "{held} ms");
            assert_eq!(ticket.held(), ms(held), "{held} ms");
            assert_eq!(c.live_id(), None, "{held} ms");
        }
    }

    #[test]
    fn suspend_while_idle_or_after_the_recording_ended_returns_none_and_changes_nothing() {
        // T-010 seam: with no recording on (before any press; while a stopped
        // recording's job is queued, with tray HotkeyError and a message shown) a
        // suspend returns None and leaves the indicator and the next deadline as they
        // were; a second suspend after one that ended a recording gives no second
        // ticket. Bite: a ticket from nothing (a fresh id), a suspend that clears
        // HotkeyError, drops the message or the queued job's Processing, a second
        // ticket for the same recording.
        let t0 = crate::clock::instant();
        let mut c = RecordingController::<Ctx>::new();
        assert!(c.suspend(t0).is_none(), "a suspend before any press");
        assert_eq!(c.indicator(), &idle());
        assert_eq!(c.next_deadline(), None);

        c.hotkey_registration(false, t0);
        c.notice(NOTICE, t0 + ms(10));
        let _queued = record(&mut c, t0 + ms(100), ms(1000));
        c.notice(NOTICE, t0 + ms(1200));
        let before = c.indicator().clone();
        let deadline = c.next_deadline();
        assert_eq!(before.tray, TrayState::HotkeyError, "premise");
        assert!(
            matches!(before.overlay, OverlayState::Message { .. }),
            "premise: {before:?}"
        );
        assert!(
            c.suspend(t0 + ms(1300)).is_none(),
            "a suspend with no recording on"
        );
        assert_eq!(
            c.indicator(),
            &before,
            "a suspend while idle changed the indicator"
        );
        assert_eq!(c.next_deadline(), deadline);

        let _ = start_in(&mut c, t0 + ms(2000), Mode::Toggle, "b");
        assert!(c.suspend(t0 + ms(2500)).is_some());
        assert!(
            c.suspend(t0 + ms(2501)).is_none(),
            "a second suspend gave a second ticket"
        );
        assert_eq!(
            c.indicator().tray,
            TrayState::HotkeyError,
            "a suspend cleared HotkeyError"
        );
    }
}
