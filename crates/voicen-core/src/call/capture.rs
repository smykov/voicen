//! Call-track capture ports and the per-track timeline (spec 007 R2, R3, R21; T-124).
//!
//! The audio callback hands blocks to a [`TrackSink`] (in the app: [`ChannelSink`], a bounded
//! queue per track that never blocks). The consumer side places every block on its track's
//! [`Timeline`]: a 16 kHz mono axis whose position is a function of the capture stamps, so
//! both tracks share one clock (`(stamp - call_start) x 16 kHz`).
//!
//! - Small offsets (device clock drift) are trimmed by a slow PI loop on the resampler's
//!   ratio, clamped to +/-500 ppm.
//! - An offset above 40 ms re-anchors at once: ahead -> zeros, behind -> the overlapping head
//!   of the block is dropped. A run of 200 ms or more inserted or dropped is reported.
//! - A channel drop is filled with exact silence; a lost track keeps advancing with zeros.
//!
//! The timeline never logs and never touches storage: it returns [`Step`]s with the samples,
//! the [`Report`]s and the levels, and the caller decides what to write or log.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::Arc;

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{
    Adjustable, Async, FixedAsync, Resampler, SincInterpolationParameters, SincInterpolationType,
    WindowFunction,
};

use super::events::{EndpointId, RefusedReason, Track};
use crate::audio::{mix_to_mono, AudioError};
use crate::platform::{CaptureHandle, DeviceId};

/// A capture instant: nanoseconds on the source's clock (QPC on Windows).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CaptureStamp(pub u64);

impl CaptureStamp {
    /// The stamp `ms` milliseconds after the clock's zero.
    pub fn from_ms(ms: u64) -> CaptureStamp {
        CaptureStamp(ms * 1_000_000)
    }

    /// The stamp in nanoseconds.
    pub fn ns(self) -> u64 {
        self.0
    }
}

/// Which device a call track opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrackDevice {
    Selected(DeviceId),
    DefaultInput,
    DefaultOutputLoopback,
}

/// Why a track could not be opened; maps one-to-one onto [`RefusedReason`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenError {
    NoDevice,
    AccessDenied,
    Busy,
    Other,
}

impl From<OpenError> for RefusedReason {
    fn from(e: OpenError) -> RefusedReason {
        match e {
            OpenError::NoDevice => RefusedReason::NoDevice,
            OpenError::AccessDenied => RefusedReason::AccessDenied,
            OpenError::Busy => RefusedReason::Busy,
            OpenError::Other => RefusedReason::Other,
        }
    }
}

/// Why a running track was lost (R4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LossCause {
    Invalidated,
    NotAvailable,
    Other,
}

impl LossCause {
    fn code(self) -> u8 {
        match self {
            LossCause::Invalidated => 1,
            LossCause::NotAvailable => 2,
            LossCause::Other => 3,
        }
    }

    fn from_code(code: u8) -> Option<LossCause> {
        match code {
            1 => Some(LossCause::Invalidated),
            2 => Some(LossCause::NotAvailable),
            3 => Some(LossCause::Other),
            _ => None,
        }
    }
}

/// The audio callback's port: hands blocks and losses over, never blocks.
pub trait TrackSink: Send + Sync {
    fn block(&self, track: Track, interleaved: &[f32], rate: u32, channels: u16, at: CaptureStamp);
    fn lost(&self, track: Track, cause: LossCause, at: CaptureStamp);
}

/// A source of call-track audio: the shell's device adapter, or a WAV file in tests.
pub trait TrackSource {
    fn open(
        &self,
        track: Track,
        device: TrackDevice,
        sink: Arc<dyn TrackSink>,
    ) -> Result<(Box<dyn CaptureHandle>, EndpointId), OpenError>;
    fn now(&self) -> CaptureStamp;
}

/// A device change the shell reports while a call's captures are open (FR-012; the
/// shell's `IMMNotificationClient`, T-150). Ids only: no friendly name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceEvent {
    /// The default render device changed: the system track follows it.
    DefaultOutputChanged,
    /// The default capture device changed: a mic on "default" follows it, a selected mic
    /// does not.
    DefaultInputChanged,
    /// The device with this id is gone (removed, disabled, unplugged).
    DeviceRemoved(DeviceId),
}

/// One capture lifetime's stream of [`DeviceEvent`]s: a non-blocking pull, `None` when
/// nothing is pending. Owned and polled by the call's device thread, dropped there when
/// the captures close (the shell unregisters its notification client in `Drop`).
pub trait DeviceEvents: Send {
    fn next(&self) -> Option<DeviceEvent>;
}

/// Opens a [`DeviceEvents`] stream. Called on the call's device thread, once per capture
/// lifetime, before the thread polls.
pub trait DeviceEventsFactory: Send + Sync {
    fn open(&self) -> Box<dyn DeviceEvents>;
}

/// FR-010: whether the default communications device differs from the default device.
/// `Err` carries the OS error code (an HRESULT); core treats every `Err`, `E_NOTFOUND`
/// included, as no difference.
pub trait CommunicationsCheck: Send + Sync {
    fn differs(&self) -> Result<bool, i32>;
}

/// What the consumer side takes out of a track's channel.
#[derive(Debug, Clone, PartialEq)]
pub enum TrackEvent {
    Block {
        interleaved: Vec<f32>,
        rate: u32,
        channels: u16,
        at: CaptureStamp,
    },
    /// A track loss. `cause` and `at` are those of the oldest loss it stands for; `merged`
    /// counts the later losses of the same track folded into it while the queue was full
    /// (0 for a single loss; saturates at [`MAX_MERGED`]), so each loss is accounted once.
    Lost {
        cause: LossCause,
        at: CaptureStamp,
        merged: u32,
    },
    /// Blocks the full channel refused, and the time they spanned.
    Dropped { blocks: u32, ms: u32 },
}

/// The drop counter packs the block count (high bits) and the dropped time in microseconds
/// (low bits) into one atomic, so the consumer never reads one without the other.
const DROP_US_BITS: u32 = 44;
const DROP_US_MASK: u64 = (1 << DROP_US_BITS) - 1;

/// The loss slot packs a whole loss into one atomic word, so no reader or producer ever
/// sees a mixed (cause, at, count): [`LossCause::code`] in the top 2 bits (never 0, so a
/// flagged loss is never the word 0), the merged count in the next 6, and `at` in 100 ns
/// units in the low 56 bits (2^56 x 100 ns is over 200 years; larger stamps saturate).
const LOST_CAUSE_SHIFT: u32 = 62;
const LOST_MERGED_SHIFT: u32 = 56;
const LOST_MERGED_MASK: u64 = 0x3f;
const LOST_AT_MASK: u64 = (1 << LOST_MERGED_SHIFT) - 1;
const LOST_AT_UNIT_NS: u64 = 100;

/// The most later losses one flagged loss counts; further ones still fold into it (the
/// slot never drops a loss) but are no longer counted.
pub const MAX_MERGED: u32 = LOST_MERGED_MASK as u32;

fn pack_lost(cause: LossCause, at: CaptureStamp, merged: u32) -> u64 {
    let at = (at.0 / LOST_AT_UNIT_NS).min(LOST_AT_MASK);
    let merged = u64::from(merged.min(MAX_MERGED));
    (u64::from(cause.code()) << LOST_CAUSE_SHIFT) | (merged << LOST_MERGED_SHIFT) | at
}

fn unpack_lost(v: u64) -> Option<(LossCause, CaptureStamp, u32)> {
    let code = u8::try_from(v >> LOST_CAUSE_SHIFT).ok()?;
    let cause = LossCause::from_code(code)?;
    let merged = u32::try_from((v >> LOST_MERGED_SHIFT) & LOST_MERGED_MASK).unwrap_or(MAX_MERGED);
    let at = CaptureStamp((v & LOST_AT_MASK) * LOST_AT_UNIT_NS);
    Some((cause, at, merged))
}

/// `older` with the losses of `newer` folded in: the older cause and `at` stay (where the
/// audio first stopped), and the count grows by `newer`'s own loss and what it counted.
fn merge_lost(older: u64, newer: u64) -> u64 {
    let merged = |v: u64| (v >> LOST_MERGED_SHIFT) & LOST_MERGED_MASK;
    let total = (merged(older) + merged(newer) + 1).min(LOST_MERGED_MASK);
    (older & !(LOST_MERGED_MASK << LOST_MERGED_SHIFT)) | (total << LOST_MERGED_SHIFT)
}

/// What one track's producer and consumer share besides the queue.
#[derive(Default)]
struct LaneShared {
    /// Dropped blocks and time not yet delivered (`blocks << 44 | us`), all of them older
    /// than a loss kept in the flag.
    dropped: AtomicU64,
    /// The loss slot: a loss that did not fit into the full queue, with the later losses
    /// folded into it (packed by `pack_lost`), 0 = none.
    lost: AtomicU64,
    /// Blocks dropped while a loss is kept in the flag (packed like `dropped`). They came
    /// after the loss, so they join `dropped` only once the loss is delivered.
    dropped_after: AtomicU64,
}

impl LaneShared {
    fn take_dropped(&self) -> Option<TrackEvent> {
        let v = self.dropped.swap(0, Ordering::AcqRel);
        (v != 0).then(|| unpack_dropped(v))
    }

    /// Flag the packed loss `v` in the slot, in one atomic step: an empty slot takes it as
    /// is; an occupied one keeps the older of the two losses' cause and `at` and counts the
    /// other (`v_is_older`: `v` was claimed from the slot before what it now holds).
    fn fold_lost(&self, v: u64, v_is_older: bool) {
        let mut found = self.lost.load(Ordering::SeqCst);
        loop {
            let next = match (found, v_is_older) {
                (0, _) => v,
                (found, true) => merge_lost(v, found),
                (found, false) => merge_lost(found, v),
            };
            match self
                .lost
                .compare_exchange_weak(found, next, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return,
                Err(now) => found = now,
            }
        }
    }

    /// Takes the whole flagged loss out of the slot in one swap.
    fn take_lost(&self) -> Option<(LossCause, CaptureStamp, u32)> {
        unpack_lost(self.lost.swap(0, Ordering::SeqCst))
    }

    /// The flagged loss is gone (delivered, or there is none): the drops counted behind it
    /// become ordinary pending drops.
    fn fold_after(&self) {
        let v = self.dropped_after.swap(0, Ordering::SeqCst);
        if v != 0 {
            self.dropped.fetch_add(v, Ordering::SeqCst);
        }
    }
}

fn unpack_dropped(v: u64) -> TrackEvent {
    let blocks = u32::try_from(v >> DROP_US_BITS).unwrap_or(u32::MAX);
    let ms = u32::try_from(((v & DROP_US_MASK) + 500) / 1_000).unwrap_or(u32::MAX);
    TrackEvent::Dropped { blocks, ms }
}

/// The producer end of one track.
struct Lane {
    tx: SyncSender<TrackEvent>,
    shared: Arc<LaneShared>,
}

impl Lane {
    /// Deliver a pending drop before anything queued after it. `false` when the queue is
    /// still full (the drop stays pending, so what follows must be dropped too).
    ///
    /// A refused send puts back the packed value it took (blocks and exact microseconds), not
    /// the rounded event, so retries while the queue stays full lose no time.
    fn flush_dropped(&self) -> bool {
        let v = self.shared.dropped.swap(0, Ordering::AcqRel);
        if v == 0 {
            return true;
        }
        match self.tx.try_send(unpack_dropped(v)) {
            Ok(()) | Err(TrySendError::Disconnected(_)) => true,
            Err(TrySendError::Full(_)) => {
                self.shared.dropped.fetch_add(v, Ordering::AcqRel);
                false
            }
        }
    }

    /// Deliver a loss kept in the flag before anything sent after it. `true` when no loss is
    /// flagged any more; `false` when the queue is still full (the loss stays in the flag,
    /// so what follows must be dropped too). Call it after [`flush_dropped`](Lane::flush_dropped):
    /// a pending drop is older than the flagged loss.
    ///
    /// The claim and the put-back are each one atomic step, and the put-back merges with a
    /// loss flagged meanwhile (by a producer that broke `CaptureHandle::stop`'s contract), so
    /// neither loss is lost and no (cause, at) pair is mixed.
    fn flush_lost(&self) -> bool {
        let Some((cause, at, merged)) = self.claim_lost() else {
            self.shared.fold_after();
            return true;
        };
        match self.tx.try_send(TrackEvent::Lost { cause, at, merged }) {
            Ok(()) | Err(TrySendError::Disconnected(_)) => {
                self.shared.fold_after();
                true
            }
            Err(TrySendError::Full(_)) => {
                self.put_back_lost(cause, at, merged);
                false
            }
        }
    }

    /// Claims the flagged loss: the slot is empty afterwards. `(cause, at, merged)`, or `None`
    /// when no loss is flagged.
    fn claim_lost(&self) -> Option<(LossCause, CaptureStamp, u32)> {
        self.shared.take_lost()
    }

    /// Puts a claimed loss back. A loss flagged since the claim is newer: the claimed cause
    /// and `at` stay, and the count becomes both counts plus that newer loss.
    fn put_back_lost(&self, cause: LossCause, at: CaptureStamp, merged: u32) {
        self.shared.fold_lost(pack_lost(cause, at, merged), true);
    }

    /// Everything older than a new event is delivered first: the pending drop, the flagged
    /// loss, then the drops counted behind that loss. `false` when the queue is full before
    /// all of it is delivered; the new event then has no room.
    fn flush_pending(&self) -> bool {
        self.flush_dropped() && self.flush_lost() && self.flush_dropped()
    }

    fn count_drop(&self, frames: u64, rate: u32) {
        let us = if rate == 0 {
            0
        } else {
            (frames * 1_000_000 + u64::from(rate) / 2) / u64::from(rate)
        };
        let v = (1u64 << DROP_US_BITS) | (us & DROP_US_MASK);
        let shared = &self.shared;
        if shared.lost.load(Ordering::SeqCst) == 0 {
            shared.dropped.fetch_add(v, Ordering::AcqRel);
            return;
        }
        // Behind the flagged loss. Should the reader have taken the loss meanwhile (and
        // folded what it found), fold this one too, so it is never left behind.
        shared.dropped_after.fetch_add(v, Ordering::SeqCst);
        if shared.lost.load(Ordering::SeqCst) == 0 {
            shared.fold_after();
        }
    }
}

/// The bounded callback channel (per track: one queue, the drop counters and the loss flag).
///
/// `block` and `lost` never wait: a block that does not fit is counted (blocks and time) and
/// later delivered as one [`TrackEvent::Dropped`]; a loss that does not fit is kept in the
/// loss slot (one atomic word). A later loss that finds the slot occupied is folded into it:
/// the slot keeps the older loss's cause and `at` and counts the later one in `merged`, so
/// every loss is accounted exactly once, as its own [`TrackEvent::Lost`] or in the `merged`
/// count of the one it was folded into (up to [`MAX_MERGED`]).
///
/// Each producer keeps its track's events in order: before `block` or `lost` sends its own
/// event, it delivers what is older (the pending drop, then the flagged loss, then the drops
/// counted behind that loss), and its event has room only once all of that is delivered;
/// otherwise a block is counted as a drop. So a flagged loss reaches the queue ahead of every
/// later block, delivered or dropped, and the reader also takes it on its own once the queue
/// reads empty.
///
/// The reader's [`TrackReceiver::try_recv`] reads the queue, the drop counter and the loss
/// slot one after the other, so two windows let it read an out-of-queue item ahead of an
/// older one the producer is moving into the queue at that moment (order only; no block,
/// drop or loss is lost, and the totals are unchanged; the effect is a few ms of `at_ms` /
/// `gap_ms`):
/// - W1 (`flush_lost`): the reader finds the queue empty; the producer sends the flagged
///   `Lost` into the queue and moves the drops counted behind it into the drop counter; the
///   reader takes those later drops ahead of the queued `Lost` (until the producer's next
///   `flush_dropped` takes them first).
/// - W2 (`flush_dropped`, the mirror): the reader finds the queue empty and the drop counter
///   empty while the producer is sending the pending drop into the queue; the reader then
///   takes the flagged loss ahead of that older drop.
pub struct ChannelSink {
    mic: Lane,
    system: Lane,
}

/// The consumer end of one track's channel.
pub struct TrackReceiver {
    rx: Receiver<TrackEvent>,
    shared: Arc<LaneShared>,
}

impl ChannelSink {
    /// A sink with `capacity` queued events per track (at least 1), and the mic and system
    /// receivers.
    pub fn new(capacity: usize) -> (ChannelSink, TrackReceiver, TrackReceiver) {
        let (mic, mic_rx) = Self::lane(capacity);
        let (system, system_rx) = Self::lane(capacity);
        (ChannelSink { mic, system }, mic_rx, system_rx)
    }

    fn lane(capacity: usize) -> (Lane, TrackReceiver) {
        let (tx, rx) = mpsc::sync_channel(capacity.max(1));
        let shared = Arc::new(LaneShared::default());
        (
            Lane {
                tx,
                shared: shared.clone(),
            },
            TrackReceiver { rx, shared },
        )
    }

    fn lane_of(&self, track: Track) -> &Lane {
        match track {
            Track::Mic => &self.mic,
            Track::System => &self.system,
        }
    }
}

impl TrackSink for ChannelSink {
    fn block(&self, track: Track, interleaved: &[f32], rate: u32, channels: u16, at: CaptureStamp) {
        let lane = self.lane_of(track);
        let frames = match usize::from(channels) {
            0 => 0,
            c => (interleaved.len() / c) as u64,
        };
        if !lane.flush_pending() {
            lane.count_drop(frames, rate);
            return;
        }
        let event = TrackEvent::Block {
            interleaved: interleaved.to_vec(),
            rate,
            channels,
            at,
        };
        if let Err(TrySendError::Full(_)) = lane.tx.try_send(event) {
            lane.count_drop(frames, rate);
        }
    }

    fn lost(&self, track: Track, cause: LossCause, at: CaptureStamp) {
        let lane = self.lane_of(track);
        // What is pending happened before the loss: deliver it first when there is room.
        let room = lane.flush_pending();
        let sent = room
            && match lane.tx.try_send(TrackEvent::Lost {
                cause,
                at,
                merged: 0,
            }) {
                Ok(()) | Err(TrySendError::Disconnected(_)) => true,
                Err(TrySendError::Full(_)) => false,
            };
        if !sent {
            // Into the loss slot; a loss already there is older and keeps its place.
            lane.shared.fold_lost(pack_lost(cause, at, 0), false);
        }
    }
}

impl TrackReceiver {
    /// The next event, or `None` when nothing is pending. A pending drop comes after the
    /// blocks queued before it; a loss kept in the flag comes after the drop, and the drops
    /// counted behind the loss after the loss. The producer delivers a flagged loss itself
    /// before its next event (see [`ChannelSink`]); this read takes it when the queue is empty,
    /// with one swap of the loss slot (cause, `at` and `merged` together).
    ///
    /// The three reads are not one atomic step: while the producer moves the flagged loss or
    /// the pending drop into the queue, an out-of-queue item can be read ahead of an older one
    /// (the windows W1 and W2 in [`ChannelSink`]; order only, nothing is lost).
    pub fn try_recv(&self) -> Option<TrackEvent> {
        if let Ok(event) = self.rx.try_recv() {
            return Some(event);
        }
        if let Some(event) = self.shared.take_dropped() {
            return Some(event);
        }
        let (cause, at, merged) = self.shared.take_lost()?;
        self.shared.fold_after();
        Some(TrackEvent::Lost { cause, at, merged })
    }
}

/// Something the timeline reports instead of logging.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Report {
    /// A span of 200 ms or more inserted (as zeros) or dropped (as overlap).
    Gap { at_ms: u64, gap_ms: u64 },
    /// A full channel dropped `blocks` blocks spanning `ms`.
    Dropped { blocks: u32, ms: u32 },
}

/// What one timeline call produced.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Step {
    /// 16 kHz mono samples, in order, to hand to the encoder.
    pub pcm: Vec<f32>,
    pub reports: Vec<Report>,
    /// One linear RMS (0..1) per completed 1600-sample window of `pcm`.
    pub levels: Vec<f32>,
}

/// The output rate of every track.
const OUT_RATE: f64 = 16_000.0;
/// Output samples per nanosecond of stamp time.
const PER_NS: f64 = OUT_RATE / 1e9;
/// Offsets above this re-anchor at once (40 ms).
const STEP_SAMPLES: f64 = 40.0 * 16.0;
/// Runs inserted or dropped from this length on are reported (200 ms).
const GAP_SAMPLES: f64 = 200.0 * 16.0;
/// A live track is filled by `advance_to` only this far behind the stamp (200 ms).
const HOLD_OFF_SAMPLES: f64 = 200.0 * 16.0;
/// The slow loop's trim limit (500 ppm).
const MAX_ADJ: f64 = 500e-6;
/// The resampler's ratio range around the nominal one (above `1 + MAX_ADJ`).
const MAX_RELATIVE: f64 = 1.001;
/// PI gains on the offset in seconds: natural frequency 0.1 rad/s, damping 0.7.
const KP: f64 = 0.14;
const KI: f64 = 0.01;
/// The loop's time step is capped so a long pause does not kick the integrator.
const MAX_DT_S: f64 = 1.0;
/// One level per 100 ms of output.
const LEVEL_WINDOW: usize = 1_600;
/// The sinc filter length (input frames).
const SINC_LEN: usize = 64;

/// One input rate's streaming resampler to 16 kHz, with its input queue.
struct Converter {
    rate: u32,
    resampler: Async<f32>,
    /// Input frames per `process` call (10 ms).
    chunk: usize,
    /// Mono input not yet handed to the resampler.
    fifo: Vec<f32>,
    /// Output position (on the track's axis) of `fifo[0]`.
    proc_pos: f64,
    /// Leading output samples to discard (the start lands before the filter delay).
    skip: usize,
    /// Nominal output samples per input frame (`16000 / rate`).
    per_frame: f64,
    /// The relative ratio in force (`1 + ratio_adj`).
    rel: f64,
    out: Vec<f32>,
}

impl Converter {
    fn new(rate: u32, rel: f64) -> Result<Converter, AudioError> {
        let per_frame = OUT_RATE / f64::from(rate);
        let chunk = usize::try_from(rate / 100).unwrap_or(1).max(1);
        let params = SincInterpolationParameters::new(SINC_LEN, WindowFunction::BlackmanHarris2)
            .interpolation(SincInterpolationType::Linear);
        let mut resampler = Async::<f32>::new_sinc(
            per_frame,
            MAX_RELATIVE,
            &params,
            chunk,
            1,
            FixedAsync::Input,
        )
        .map_err(|_| AudioError::Resample)?;
        resampler
            .set_resample_ratio_relative(rel, false)
            .map_err(|_| AudioError::Resample)?;
        let out = vec![0.0; resampler.output_frames_max()];
        Ok(Converter {
            rate,
            resampler,
            chunk,
            fifo: Vec::new(),
            proc_pos: 0.0,
            skip: 0,
            per_frame,
            rel,
            out,
        })
    }

    /// The resampler's delay in output samples.
    fn delay(&self) -> f64 {
        self.resampler.output_delay() as f64
    }

    /// Output samples per input frame at the current trim.
    fn out_per_in(&self) -> f64 {
        self.per_frame * self.rel
    }

    /// Output position of the next input frame appended.
    fn in_pos(&self) -> f64 {
        self.proc_pos + self.fifo.len() as f64 * self.out_per_in()
    }

    fn set_rel(&mut self, rel: f64) -> Result<(), AudioError> {
        self.resampler
            .set_resample_ratio_relative(rel, false)
            .map_err(|_| AudioError::Resample)?;
        self.rel = rel;
        Ok(())
    }

    /// Resample every full chunk of the queue, appending the output to `dst`.
    fn run(&mut self, dst: &mut Vec<f32>) -> Result<(), AudioError> {
        let mut off = 0;
        let mut result = Ok(());
        while self.fifo.len() - off >= self.chunk {
            let input = &self.fifo[off..off + self.chunk];
            let produced = match process(&mut self.resampler, input, &mut self.out) {
                Ok(n) => n,
                Err(e) => {
                    result = Err(e);
                    break;
                }
            };
            self.proc_pos += self.chunk as f64 * self.out_per_in();
            let skipped = self.skip.min(produced);
            self.skip -= skipped;
            dst.extend_from_slice(&self.out[skipped..produced]);
            off += self.chunk;
        }
        self.fifo.drain(..off);
        result
    }
}

/// One `process_into_buffer` call on mono slices; the number of output frames.
fn process(
    resampler: &mut Async<f32>,
    input: &[f32],
    out: &mut [f32],
) -> Result<usize, AudioError> {
    let input = InterleavedSlice::new(input, 1, input.len()).map_err(|_| AudioError::Resample)?;
    let frames = out.len();
    let mut output = InterleavedSlice::new_mut(out, 1, frames).map_err(|_| AudioError::Resample)?;
    let (_, produced) = resampler
        .process_into_buffer(&input, &mut output, None)
        .map_err(|_| AudioError::Resample)?;
    Ok(produced)
}

/// A contiguous span inserted or dropped, on the output axis.
#[derive(Debug, Clone, Copy, Default)]
struct Run {
    start: f64,
    len: f64,
}

impl Run {
    fn add(&mut self, start: f64, len: f64) {
        if self.len <= 0.0 {
            self.start = start;
            self.len = 0.0;
        }
        self.len += len;
    }

    /// The report for a run of 200 ms or more; the run ends either way.
    fn close(&mut self) -> Option<Report> {
        let run = std::mem::take(self);
        (run.len + 0.5 >= GAP_SAMPLES).then(|| Report::Gap {
            at_ms: (run.start.max(0.0) / 16.0).round() as u64,
            gap_ms: (run.len / 16.0).round() as u64,
        })
    }
}

/// One track's 16 kHz axis, placed from capture stamps.
///
/// Invariant: after any call, `written()` is within the resampler's delay (a few ms) of
/// `(S - call_start) x 16 kHz` for the latest stamp `S` handled, unless the slow loop is
/// still absorbing an offset below 40 ms. Every sample comes from a block or is a zero the
/// timeline inserted.
pub struct Timeline {
    track: Track,
    call_start: CaptureStamp,
    written: u64,
    lost: bool,
    conv: Option<Converter>,
    adj: f64,
    integ: f64,
    loop_at: Option<CaptureStamp>,
    reanchors: u32,
    fill: Run,
    drop: Run,
    level_sum: f64,
    level_len: usize,
    mono: Vec<f32>,
    scratch: Vec<f32>,
}

impl Timeline {
    pub fn new(track: Track, call_start: CaptureStamp) -> Timeline {
        Timeline {
            track,
            call_start,
            written: 0,
            lost: false,
            conv: None,
            adj: 0.0,
            integ: 0.0,
            loop_at: None,
            reanchors: 0,
            fill: Run::default(),
            drop: Run::default(),
            level_sum: 0.0,
            level_len: 0,
            mono: Vec::new(),
            scratch: Vec::new(),
        }
    }

    /// The track this timeline places.
    pub fn track(&self) -> Track {
        self.track
    }

    /// Place a block whose first frame was captured at `at`.
    ///
    /// A block after a loss revives the track. On `Err` nothing was emitted.
    pub fn push(
        &mut self,
        interleaved: &[f32],
        rate: u32,
        channels: u16,
        at: CaptureStamp,
    ) -> Result<Step, AudioError> {
        let mut mono = std::mem::take(&mut self.mono);
        mono.clear();
        let result = match mix_to_mono(interleaved, channels, &mut mono) {
            Err(e) => Err(e),
            Ok(()) if rate == 0 => Err(AudioError::ZeroRate),
            Ok(()) => {
                let saved = (self.written, self.level_sum, self.level_len);
                let placed = self.place(&mono, rate, at);
                if placed.is_err() {
                    // A resampler failure: forget the converter and what this call emitted;
                    // the next block starts afresh at its own stamp.
                    self.conv = None;
                    (self.written, self.level_sum, self.level_len) = saved;
                }
                placed
            }
        };
        self.mono = mono;
        result
    }

    fn place(&mut self, mono: &[f32], rate: u32, at: CaptureStamp) -> Result<Step, AudioError> {
        let mut step = Step::default();
        let expected = self.pos(at);
        let fresh = match &self.conv {
            Some(c) if c.rate == rate => None,
            _ => Some(Converter::new(rate, 1.0 + self.adj)?),
        };
        let mut head = 0usize;
        if let Some(mut conv) = fresh {
            // A new start (first block, after a loss, or a new rate): flush the old
            // converter, then put the block's first frame exactly at its stamp position.
            self.retire(&mut step);
            if self.lost {
                self.lost = false;
                self.fill = Run::default();
                self.drop = Run::default();
            }
            let floor = self.written as f64;
            let target = expected.max(floor);
            let per = conv.out_per_in();
            head = frames_for(target - expected, per);
            if target > expected.max(0.0) {
                self.drop.add(target, target - expected.max(0.0));
            }
            let lead = target - conv.delay() - floor;
            if lead >= 0.5 {
                let zeros = lead.round() as u64;
                self.fill.add(floor, zeros as f64);
                self.emit_zeros(&mut step, zeros);
            } else if lead < 0.0 {
                conv.skip = (-lead).round() as usize;
            }
            conv.proc_pos = target;
            self.conv = Some(conv);
            self.loop_at = Some(at);
        } else if let Some(conv) = self.conv.as_mut() {
            let in_pos = conv.in_pos();
            let error = expected - in_pos;
            let per = conv.out_per_in();
            if error > STEP_SAMPLES {
                let zeros = frames_for(error, per);
                conv.fifo.resize(conv.fifo.len() + zeros, 0.0);
                self.fill.add(in_pos, zeros as f64 * per);
                self.reanchor(at)?;
            } else if error < -STEP_SAMPLES {
                head = frames_for(-error, per).min(mono.len());
                self.drop.add(in_pos, head as f64 * per);
                self.reanchor(at)?;
            } else {
                self.steer(error, at)?;
            }
        }
        let kept = mono.get(head..).unwrap_or(&[]);
        if !kept.is_empty() {
            step.reports.extend(self.fill.close());
            step.reports.extend(self.drop.close());
        }
        if let Some(conv) = self.conv.as_mut() {
            conv.fifo.extend_from_slice(kept);
        }
        self.drain(&mut step)?;
        Ok(step)
    }

    /// Zero-fill exactly `ms` for `blocks` blocks the channel dropped.
    ///
    /// The converter is flushed exactly up to its input position and retired first, so every
    /// frame handed to it before the drop is written before the silence; then exactly `ms * 16`
    /// zeros follow. The next block re-enters through [`place`](Timeline::place)'s
    /// fresh-converter path and lands at its own stamp position.
    pub fn dropped(&mut self, blocks: u32, ms: u32) -> Step {
        let mut step = Step::default();
        let zeros = u64::from(ms) * 16;
        self.retire(&mut step);
        self.emit_zeros(&mut step, zeros);
        step.reports.push(Report::Dropped { blocks, ms });
        step
    }

    /// Mark the track lost at `at`: what is still inside the resampler is flushed, then zeros
    /// up to `at`. Later [`advance_to`](Timeline::advance_to) calls fill zeros without a
    /// hold-off.
    pub fn lost(&mut self, _cause: LossCause, at: CaptureStamp) -> Step {
        let mut step = Step::default();
        self.retire(&mut step);
        self.lost = true;
        self.fill = Run::default();
        self.drop = Run::default();
        self.adj = 0.0;
        self.integ = 0.0;
        let target = self.pos(at);
        self.fill_direct(&mut step, target);
        step
    }

    /// The other track's stamp, or the session tick: advance this track to `at`.
    ///
    /// A lost track is filled with zeros up to `at`; a live one only up to 200 ms before it,
    /// so a block that arrives late is never clipped.
    pub fn advance_to(&mut self, at: CaptureStamp) -> Step {
        let mut step = Step::default();
        let expected = self.pos(at);
        if self.lost {
            self.fill_direct(&mut step, expected);
            return step;
        }
        let target = expected - HOLD_OFF_SAMPLES;
        match self.conv.as_mut() {
            None => {
                let floor = self.written as f64;
                if target - floor >= 0.5 {
                    self.fill.add(floor, (target - floor).round());
                    self.fill_direct(&mut step, target);
                }
            }
            Some(conv) => {
                let in_pos = conv.in_pos();
                let per = conv.out_per_in();
                let zeros = frames_for(target - in_pos, per);
                if zeros > 0 {
                    conv.fifo.resize(conv.fifo.len() + zeros, 0.0);
                    self.fill.add(in_pos, zeros as f64 * per);
                    // Unreachable by construction (decisions #378): the ratio is clamped to
                    // 1 ± MAX_ADJ, inside MAX_RELATIVE, and the converter feeds exactly
                    // `chunk` frames into a buffer of `output_frames_max()`. Release keeps
                    // the length with zeros; debug builds stop here.
                    let drained = self.drain(&mut step);
                    debug_assert!(drained.is_ok(), "resampler error in advance_to");
                    if drained.is_err() {
                        self.conv = None;
                        self.fill_direct(&mut step, target);
                    }
                }
            }
        }
        step
    }

    /// The track ends: what is still inside the resampler is flushed exactly up to the
    /// last block's end. A later block starts afresh at its own stamp.
    pub fn flush(&mut self) -> Step {
        let mut step = Step::default();
        self.retire(&mut step);
        step
    }

    /// 16 kHz samples emitted so far.
    pub fn written(&self) -> u64 {
        self.written
    }

    /// The slow loop's relative ratio trim, in ppm (positive = output stretched).
    pub fn ratio_adj_ppm(&self) -> f64 {
        self.adj * 1e6
    }

    /// How many times the offset exceeded 40 ms and the timeline re-anchored at once.
    pub fn reanchors(&self) -> u32 {
        self.reanchors
    }

    pub fn is_lost(&self) -> bool {
        self.lost
    }

    /// Where `at` lies on this track's axis, in whole ms from the call start (0 for a stamp
    /// before it).
    pub fn position_ms(&self, at: CaptureStamp) -> u64 {
        at.0.saturating_sub(self.call_start.0) / 1_000_000
    }

    /// The output position of `at` (negative before the call start).
    fn pos(&self, at: CaptureStamp) -> f64 {
        (at.0 as f64 - self.call_start.0 as f64) * PER_NS
    }

    /// A step re-anchor: count it and restart the slow loop from zero.
    fn reanchor(&mut self, at: CaptureStamp) -> Result<(), AudioError> {
        self.reanchors = self.reanchors.saturating_add(1);
        self.integ = 0.0;
        self.adj = 0.0;
        self.loop_at = Some(at);
        match self.conv.as_mut() {
            Some(conv) => conv.set_rel(1.0),
            None => Ok(()),
        }
    }

    /// One PI update on an offset below the step threshold (`error` in output samples,
    /// positive = the block belongs later than the output has reached).
    fn steer(&mut self, error: f64, at: CaptureStamp) -> Result<(), AudioError> {
        let dt = self
            .loop_at
            .map_or(0.0, |prev| at.0.saturating_sub(prev.0) as f64 / 1e9)
            .min(MAX_DT_S);
        self.loop_at = Some(at);
        let e = error / OUT_RATE;
        let proportional = KP * e;
        let candidate = self.integ + KI * e * dt;
        let unclamped = proportional + candidate;
        // Anti-windup: the integrator does not grow while the output is saturated in the
        // direction the offset pushes.
        if unclamped.abs() <= MAX_ADJ || unclamped.signum() != e.signum() {
            self.integ = candidate.clamp(-MAX_ADJ, MAX_ADJ);
        }
        self.adj = (proportional + self.integ).clamp(-MAX_ADJ, MAX_ADJ);
        match self.conv.as_mut() {
            Some(conv) => conv.set_rel(1.0 + self.adj),
            None => Ok(()),
        }
    }

    /// Resample what is queued and emit it.
    fn drain(&mut self, step: &mut Step) -> Result<(), AudioError> {
        let Some(conv) = self.conv.as_mut() else {
            return Ok(());
        };
        let mut out = std::mem::take(&mut self.scratch);
        out.clear();
        let result = conv.run(&mut out);
        self.emit(step, &out);
        self.scratch = out;
        result
    }

    /// Flush the converter exactly up to its input position and drop it.
    fn retire(&mut self, step: &mut Step) {
        let Some(mut conv) = self.conv.take() else {
            return;
        };
        let end = conv.in_pos().round().max(0.0);
        let need = (end - self.written as f64).max(0.0) as usize;
        let mut out = std::mem::take(&mut self.scratch);
        out.clear();
        // The tail needs at most the filter delay plus one chunk; bounded in any case.
        for _ in 0..64 {
            if out.len() >= need {
                break;
            }
            let pad = conv.chunk - conv.fifo.len() % conv.chunk;
            conv.fifo.resize(conv.fifo.len() + pad, 0.0);
            // Unreachable by construction (decisions #378): the ratio is clamped to
            // 1 ± MAX_ADJ, inside MAX_RELATIVE, and the input is padded to whole chunks.
            // Release pads the rest with zeros below; debug builds stop here.
            let ran = conv.run(&mut out);
            debug_assert!(ran.is_ok(), "resampler error in retire");
            if ran.is_err() {
                break;
            }
        }
        out.truncate(need);
        self.emit(step, &out);
        self.scratch = out;
        self.fill_direct(step, end);
    }

    /// Emit zeros up to `target` (output position), if it is ahead.
    fn fill_direct(&mut self, step: &mut Step, target: f64) {
        let floor = self.written as f64;
        if target - floor >= 0.5 {
            self.emit_zeros(step, (target - floor).round() as u64);
        }
    }

    fn emit(&mut self, step: &mut Step, samples: &[f32]) {
        for &x in samples {
            let x = f64::from(x);
            self.level_sum += x * x;
            self.level_len += 1;
            if self.level_len == LEVEL_WINDOW {
                self.push_level(step);
            }
        }
        step.pcm.extend_from_slice(samples);
        self.written += samples.len() as u64;
    }

    fn emit_zeros(&mut self, step: &mut Step, count: u64) {
        let Ok(count) = usize::try_from(count) else {
            return;
        };
        let mut left = count;
        while left > 0 {
            let take = (LEVEL_WINDOW - self.level_len).min(left);
            self.level_len += take;
            left -= take;
            if self.level_len == LEVEL_WINDOW {
                self.push_level(step);
            }
        }
        step.pcm.resize(step.pcm.len() + count, 0.0);
        self.written += count as u64;
    }

    fn push_level(&mut self, step: &mut Step) {
        let rms = (self.level_sum / LEVEL_WINDOW as f64).sqrt().min(1.0);
        step.levels.push(rms as f32);
        self.level_sum = 0.0;
        self.level_len = 0;
    }
}

/// Input frames that cover `span` output samples at `per` samples per frame (0 if none).
fn frames_for(span: f64, per: f64) -> usize {
    if span <= 0.0 || per <= 0.0 {
        return 0;
    }
    (span / per).round() as usize
}

#[cfg(test)]
mod tests {
    //! T-124 red tests. No wall clock and no thread: the timeline is a pure function of the
    //! stamps the tests hand it (core-tests.md), so every verdict is deterministic.

    use std::sync::{Arc, Mutex, PoisonError};

    use super::super::wav_source::WavTrackSource;
    use super::*;

    fn ms(n: u64) -> CaptureStamp {
        CaptureStamp::from_ms(n)
    }

    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Everything a timeline emitted, in order.
    #[derive(Default)]
    struct Out {
        pcm: Vec<f32>,
        reports: Vec<Report>,
        levels: Vec<f32>,
    }

    impl Out {
        fn add(&mut self, s: Step) {
            self.pcm.extend(s.pcm);
            self.reports.extend(s.reports);
            self.levels.extend(s.levels);
        }

        fn gaps(&self) -> Vec<(u64, u64)> {
            self.reports
                .iter()
                .filter_map(|r| match r {
                    Report::Gap { at_ms, gap_ms } => Some((*at_ms, *gap_ms)),
                    Report::Dropped { .. } => None,
                })
                .collect()
        }
    }

    fn n(count_ms: u64, per_ms: u64) -> usize {
        usize::try_from(count_ms * per_ms).unwrap()
    }

    /// Push 16 kHz mono blocks of `v`, `block_ms` long, from `from` up to (not past) `to`.
    fn feed(tl: &mut Timeline, out: &mut Out, from: u64, to: u64, block_ms: u64, v: f32) {
        let data = vec![v; n(block_ms, 16)];
        let mut t = from;
        while t < to {
            out.add(tl.push(&data, 16_000, 1, ms(t)).unwrap());
            t += block_ms;
        }
    }

    fn push_mono(tl: &mut Timeline, out: &mut Out, at: u64, data: &[f32]) {
        out.add(tl.push(data, 16_000, 1, ms(at)).unwrap());
    }

    fn mic() -> Timeline {
        Timeline::new(Track::Mic, ms(0))
    }

    fn near(a: u64, b: u64, tol: u64) -> bool {
        a.abs_diff(b) <= tol
    }

    // ---- placement (AC-1) ---------------------------------------------------------------

    /// A block of 100 ms silence then a 0.5 plateau, `frames` long at `rate`.
    fn step_block(rate: usize, channels: usize, left_right: [f32; 2]) -> Vec<f32> {
        let frames = rate; // 1 s
        let lead = rate / 10; // 100 ms
        let mut v = Vec::with_capacity(frames * channels);
        for f in 0..frames {
            for c in 0..channels {
                v.push(if f < lead { 0.0 } else { left_right[c.min(1)] });
            }
        }
        v
    }

    fn onset(pcm: &[f32]) -> usize {
        pcm.iter()
            .position(|x| *x > 0.25)
            .expect("no onset in the output")
    }

    #[test]
    fn a_48k_stereo_block_lands_at_the_stamp_position_downmixed_and_resampled() {
        // call_start 1 s; block stamped 500 ms later; its step is 100 ms into the block.
        let mut tl = Timeline::new(Track::System, ms(1_000));
        let mut out = Out::default();
        out.add(
            tl.push(&step_block(48_000, 2, [1.0, 0.0]), 48_000, 2, ms(1_500))
                .unwrap(),
        );
        // A follower block so the resampler's tail is out.
        out.add(
            tl.push(&vec![0.5; 2 * 4_800], 48_000, 2, ms(2_500))
                .unwrap(),
        );
        let at = onset(&out.pcm);
        assert!(near(at as u64, 8_000 + 1_600, 80), "onset at {at}");
        // Everything before the block is exact zeros (the file starts at the call start).
        assert!(out.pcm[..9_400].iter().all(|x| x.abs() < 1e-6));
        // Downmix is the channel average: (1.0 + 0.0) / 2.
        assert!(out.pcm[at + 800..at + 6_000]
            .iter()
            .all(|x| (x - 0.5).abs() < 0.02));
    }

    #[test]
    fn a_16k_mono_block_lands_at_the_stamp_position() {
        let mut tl = Timeline::new(Track::Mic, ms(1_000));
        let mut out = Out::default();
        out.add(
            tl.push(&step_block(16_000, 1, [0.5, 0.5]), 16_000, 1, ms(1_500))
                .unwrap(),
        );
        out.add(tl.push(&vec![0.5; 1_600], 16_000, 1, ms(2_500)).unwrap());
        let at = onset(&out.pcm);
        assert!(near(at as u64, 8_000 + 1_600, 80), "onset at {at}");
        assert!(out.pcm[..9_400].iter().all(|x| x.abs() < 1e-6));
        assert!(out.pcm[at + 800..at + 6_000]
            .iter()
            .all(|x| (x - 0.5).abs() < 0.02));
    }

    #[test]
    fn a_ragged_block_is_an_error_not_a_panic() {
        let mut tl = mic();
        assert_eq!(
            tl.push(&[0.0; 5], 48_000, 2, ms(0)),
            Err(AudioError::RaggedFrames)
        );
        assert_eq!(
            tl.push(&[0.0; 4], 48_000, 0, ms(0)),
            Err(AudioError::ZeroChannels)
        );
        assert_eq!(tl.push(&[0.0; 4], 0, 1, ms(0)), Err(AudioError::ZeroRate));
    }

    // ---- drift (AC-2) -------------------------------------------------------------------

    /// A sink that places everything straight on a timeline and keeps what the checks need.
    struct Direct {
        timeline: Mutex<Timeline>,
        last: Mutex<CaptureStamp>,
        max_abs_ppm: Mutex<f64>,
        gaps: Mutex<Vec<(u64, u64)>>,
    }

    impl Direct {
        fn new(track: Track, call_start: CaptureStamp) -> Arc<Direct> {
            Arc::new(Direct {
                timeline: Mutex::new(Timeline::new(track, call_start)),
                last: Mutex::new(call_start),
                max_abs_ppm: Mutex::new(0.0),
                gaps: Mutex::new(Vec::new()),
            })
        }
    }

    impl TrackSink for Direct {
        fn block(&self, _: Track, interleaved: &[f32], rate: u32, channels: u16, at: CaptureStamp) {
            let mut tl = lock(&self.timeline);
            let step = tl.push(interleaved, rate, channels, at).unwrap();
            for r in &step.reports {
                if let Report::Gap { at_ms, gap_ms } = r {
                    lock(&self.gaps).push((*at_ms, *gap_ms));
                }
            }
            let mut max = lock(&self.max_abs_ppm);
            *max = max.max(tl.ratio_adj_ppm().abs());
            *lock(&self.last) = at;
        }
        fn lost(&self, _: Track, _: LossCause, _: CaptureStamp) {}
    }

    /// A 1 s silent 16-bit mono 16 kHz WAV; the source pushes silence past its end.
    fn silent_wav() -> Vec<u8> {
        let data = vec![0u8; 32_000];
        let mut v = Vec::new();
        v.extend_from_slice(b"RIFF");
        v.extend_from_slice(&(36 + 32_000u32).to_le_bytes());
        v.extend_from_slice(b"WAVEfmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes());
        v.extend_from_slice(&16_000u32.to_le_bytes());
        v.extend_from_slice(&32_000u32.to_le_bytes());
        v.extend_from_slice(&2u16.to_le_bytes());
        v.extend_from_slice(&16u16.to_le_bytes());
        v.extend_from_slice(b"data");
        v.extend_from_slice(&32_000u32.to_le_bytes());
        v.extend_from_slice(&data);
        v
    }

    /// Run a track fed by a WAV source with drift `d` for `secs` of QPC time.
    fn run_drifting(track: Track, d: f64, secs: u64) -> Arc<Direct> {
        let sink = Direct::new(track, ms(1_000));
        let src = WavTrackSource::from_bytes(&silent_wav())
            .unwrap()
            .with_block_ms(100)
            .with_drift(d)
            .with_start(ms(1_000));
        let _open = src
            .open(track, TrackDevice::DefaultInput, sink.clone())
            .unwrap();
        src.pump(ms(1_000 + secs * 1_000));
        sink
    }

    fn end_error(sink: &Direct) -> u64 {
        let last = lock(&sink.last).ns() - 1_000_000_000;
        let expected_end = last * 16 / 1_000_000 + 1_600; // last stamp + one 100 ms block
        lock(&sink.timeline).written().abs_diff(expected_end)
    }

    #[test]
    fn plus_and_minus_50_ppm_sources_stay_within_20_ms_at_minute_60() {
        let fast = run_drifting(Track::Mic, 50e-6, 3_600);
        let slow = run_drifting(Track::System, -50e-6, 3_600);
        // Both tracks are compared at ONE stamp: each track's placement error is measured
        // against the position its own last stamp implies (the two sources' last stamps
        // differ by up to a block, so their raw `written()` values must not be compared),
        // and the difference of the signed errors is the cross-track offset at one stamp.
        let signed = |s: &Direct| -> i64 {
            let last = lock(&s.last).ns() - 1_000_000_000;
            let expected_end = (last * 16 / 1_000_000 + 1_600) as i64;
            lock(&s.timeline).written() as i64 - expected_end
        };
        let (ef, es) = (signed(&fast), signed(&slow));
        assert!(
            (ef - es).abs() <= 320,
            "tracks differ by {} samples at one stamp (errors {ef} / {es})",
            (ef - es).abs()
        );
        assert!(
            end_error(&fast) <= 320,
            "fast track off by {}",
            end_error(&fast)
        );
        assert!(
            end_error(&slow) <= 320,
            "slow track off by {}",
            end_error(&slow)
        );
        // The slow loop did the work: no step re-anchor, and the trim has the sign that
        // cancels the source's drift (a fast device delivers too many samples per second).
        assert_eq!(lock(&fast.timeline).reanchors(), 0);
        assert_eq!(lock(&slow.timeline).reanchors(), 0);
        let (pf, ps) = (
            lock(&fast.timeline).ratio_adj_ppm(),
            lock(&slow.timeline).ratio_adj_ppm(),
        );
        assert!((pf + 50.0).abs() < 20.0, "fast ratio_adj {pf} ppm");
        assert!((ps - 50.0).abs() < 20.0, "slow ratio_adj {ps} ppm");
    }

    #[test]
    fn a_1000_ppm_feed_keeps_ratio_adj_clamped_at_500_ppm_and_still_reanchors() {
        for d in [1000e-6, -1000e-6, 5000e-6] {
            let sink = run_drifting(Track::Mic, d, 600);
            let max = *lock(&sink.max_abs_ppm);
            assert!(max <= 500.0 + 1e-6, "d={d}: ratio_adj reached {max} ppm");
            assert!(max >= 250.0, "d={d}: the loop never pushed ({max} ppm)");
            assert!(lock(&sink.timeline).reanchors() > 0, "d={d}: no re-anchor");
            // Re-anchoring keeps the position inside the step threshold (plus a block).
            assert!(
                end_error(&sink) <= 40 * 16 + 1_600 / 2,
                "d={d}: off by {}",
                end_error(&sink)
            );
        }
    }

    // ---- re-anchor and gaps (AC-3) -------------------------------------------------------

    fn ahead_by(gap_ms: u64) -> (Timeline, Out) {
        let mut tl = mic();
        let mut out = Out::default();
        feed(&mut tl, &mut out, 0, 100, 10, 0.5);
        feed(&mut tl, &mut out, 100 + gap_ms, 300 + gap_ms, 10, 0.5);
        (tl, out)
    }

    #[test]
    fn a_block_41_ms_ahead_is_preceded_by_exactly_the_missing_zeros() {
        let (tl, out) = ahead_by(41);
        // Zeros fill the 41 ms hole (1600..2256); the margins leave room for filter ringing.
        assert!(out.pcm[1_760..2_096].iter().all(|x| x.abs() < 1e-4));
        assert!(out.pcm[200..1_440].iter().all(|x| *x > 0.4));
        assert!(out.pcm[2_416..4_400].iter().all(|x| *x > 0.4));
        assert!(
            near(tl.written(), 341 * 16, 320),
            "written {}",
            tl.written()
        );
        assert_eq!(tl.reanchors(), 1);
    }

    #[test]
    fn a_block_39_ms_ahead_is_left_to_the_slow_loop() {
        let (tl, out) = ahead_by(39);
        assert!(
            out.pcm[200..4_400].iter().all(|x| *x > 0.4),
            "zeros were inserted"
        );
        assert!(
            near(tl.written(), 300 * 16, 320),
            "written {}",
            tl.written()
        );
        assert_eq!(tl.reanchors(), 0);
    }

    /// 100 ms of 0.5, then a 100 ms block `back` ms before the written end: its head (0.9)
    /// overlaps what is written, its rest is 0.2; then 0.2 follows contiguously.
    fn behind_by(back: u64) -> (Timeline, Out) {
        let mut tl = mic();
        let mut out = Out::default();
        feed(&mut tl, &mut out, 0, 100, 10, 0.5);
        let head = n(back, 16);
        let mut block = vec![0.9; head];
        block.extend(vec![0.2; 1_600 - head]);
        push_mono(&mut tl, &mut out, 100 - back, &block);
        feed(&mut tl, &mut out, 200 - back, 300, 10, 0.2);
        (tl, out)
    }

    #[test]
    fn a_block_41_ms_behind_has_its_overlap_dropped() {
        let (tl, out) = behind_by(41);
        assert!(
            out.pcm[1_760..].iter().all(|x| *x < 0.6),
            "the overlapping head was kept"
        );
        assert!(
            near(tl.written(), 300 * 16, 320),
            "written {}",
            tl.written()
        );
        assert_eq!(tl.reanchors(), 1);
    }

    #[test]
    fn a_block_39_ms_behind_keeps_all_its_samples() {
        let (tl, out) = behind_by(39);
        assert!(
            out.pcm[1_600..].iter().any(|x| *x > 0.8),
            "the head was dropped"
        );
        assert!(
            near(tl.written(), 339 * 16, 320),
            "written {}",
            tl.written()
        );
        assert_eq!(tl.reanchors(), 0);
    }

    #[test]
    fn a_gap_of_200_ms_is_reported_and_one_of_199_ms_is_not() {
        let (_, out) = ahead_by(200);
        let gaps = out.gaps();
        assert_eq!(gaps.len(), 1, "{gaps:?}");
        assert!(
            near(gaps[0].0, 100, 10) && near(gaps[0].1, 200, 8),
            "{gaps:?}"
        );

        let (_, out) = ahead_by(199);
        assert!(out.gaps().is_empty(), "{:?}", out.gaps());
        assert!(
            out.pcm[1_760..4_700].iter().any(|x| x.abs() < 1e-4),
            "199 ms is still filled"
        );
    }

    #[test]
    fn an_overlap_of_250_ms_dropped_is_reported_as_a_gap_and_199_ms_is_not() {
        for (back, reported) in [(250u64, true), (199, false)] {
            let mut tl = mic();
            let mut out = Out::default();
            feed(&mut tl, &mut out, 0, 1_000, 100, 0.5);
            push_mono(&mut tl, &mut out, 1_000 - back, &vec![0.5; n(500, 16)]);
            let gaps = out.gaps();
            if reported {
                assert_eq!(gaps.len(), 1, "back={back}: {gaps:?}");
                assert!(near(gaps[0].1, back, 10), "{gaps:?}");
            } else {
                assert!(gaps.is_empty(), "back={back}: {gaps:?}");
            }
        }
    }

    // ---- lost and silent tracks (AC-4) ---------------------------------------------------

    #[test]
    fn a_lost_track_keeps_advancing_with_zeros_from_the_other_tracks_stamps() {
        let mut tl = mic();
        let mut out = Out::default();
        feed(&mut tl, &mut out, 0, 100, 10, 0.5);
        out.add(tl.lost(LossCause::Invalidated, ms(100)));
        assert!(tl.is_lost());
        let kept = out.pcm.len();
        out.add(tl.advance_to(ms(1_000)));
        assert!(
            near(tl.written(), 1_000 * 16, 160),
            "written {}",
            tl.written()
        );
        out.add(tl.advance_to(ms(2_000)));
        assert!(
            near(tl.written(), 2_000 * 16, 160),
            "written {}",
            tl.written()
        );
        // Whatever of the real audio was still inside the resampler is out within 10 ms of the
        // loss; everything after is exact zeros.
        assert!(out.pcm[kept + 160..].iter().all(|x| *x == 0.0));
        assert_eq!(tl.written(), out.pcm.len() as u64);
        // A stamp that is not later adds nothing.
        let step = tl.advance_to(ms(1_500));
        assert!(step.pcm.is_empty() && step.levels.is_empty());
    }

    #[test]
    fn a_lost_track_with_no_block_ever_still_fills_from_the_call_start() {
        let mut tl = Timeline::new(Track::System, ms(500));
        let mut out = Out::default();
        out.add(tl.lost(LossCause::NotAvailable, ms(500)));
        out.add(tl.advance_to(ms(1_500)));
        assert!(
            near(tl.written(), 1_000 * 16, 160),
            "written {}",
            tl.written()
        );
        assert!(out.pcm.iter().all(|x| *x == 0.0));
    }

    #[test]
    fn a_live_track_keeps_a_late_block_30_ms_behind_the_other_track() {
        let mut tl = mic();
        let mut out = Out::default();
        feed(&mut tl, &mut out, 0, 100, 10, 0.5);
        // The other track is at 130 ms; this track's 100..130 block has not arrived yet.
        out.add(tl.advance_to(ms(130)));
        assert!(
            tl.written() <= 1_600 + 1,
            "zeros inside the hold-off: {}",
            tl.written()
        );
        push_mono(&mut tl, &mut out, 100, &vec![0.5; n(30, 16)]);
        feed(&mut tl, &mut out, 130, 230, 10, 0.5);
        assert!(
            out.pcm[160..3_500].iter().all(|x| *x > 0.4),
            "a sample was clipped or zeroed"
        );
        assert!(
            near(tl.written(), 230 * 16, 320),
            "written {}",
            tl.written()
        );
        assert_eq!(tl.reanchors(), 0);
    }

    #[test]
    fn a_live_track_silent_past_the_hold_off_is_filled_with_zeros() {
        let mut tl = mic();
        let mut out = Out::default();
        feed(&mut tl, &mut out, 0, 100, 10, 0.5);
        out.add(tl.advance_to(ms(1_100)));
        let w = tl.written();
        assert!(
            ((1_100 - 210) * 16..=1_100 * 16 + 160).contains(&w),
            "written {w}"
        );
        assert!(out.pcm[1_760..].iter().all(|x| *x == 0.0));
        assert!(!tl.is_lost());
    }

    // ---- full callback channel (AC-5) ----------------------------------------------------

    fn blk(i: u64) -> TrackEvent {
        TrackEvent::Block {
            interleaved: vec![0.5; 160],
            rate: 16_000,
            channels: 1,
            at: ms(i * 10),
        }
    }

    fn drain(rx: &TrackReceiver) -> Vec<TrackEvent> {
        let mut v = Vec::new();
        while let Some(e) = rx.try_recv() {
            v.push(e);
            assert!(v.len() < 100, "the channel never ends");
        }
        v
    }

    #[test]
    fn a_full_channel_drops_blocks_fills_exact_silence_and_reports_the_drop() {
        let (sink, mic_rx, sys_rx) = ChannelSink::new(2);
        for i in 0..5 {
            sink.block(Track::Mic, &[0.5; 160], 16_000, 1, ms(i * 10));
        }
        sink.block(Track::System, &[0.25; 160], 16_000, 1, ms(0));

        let events = drain(&mic_rx);
        assert_eq!(
            events,
            vec![blk(0), blk(1), TrackEvent::Dropped { blocks: 3, ms: 30 }]
        );
        assert!(drain(&mic_rx).is_empty(), "a drop is reported once");
        // The other track's queue is its own: nothing dropped there.
        assert_eq!(drain(&sys_rx).len(), 1);

        let mut tl = mic();
        let mut out = Out::default();
        let mut dropped_step = None;
        let mut pre_drop = (0usize, 0usize);
        for e in events {
            match e {
                TrackEvent::Block {
                    interleaved,
                    rate,
                    channels,
                    at,
                } => {
                    out.add(tl.push(&interleaved, rate, channels, at).unwrap());
                }
                TrackEvent::Dropped { blocks, ms } => {
                    let end = in_pos_of(&tl);
                    pre_drop = (end - usize::try_from(tl.written()).unwrap(), end);
                    let step = tl.dropped(blocks, ms);
                    dropped_step = Some(step.clone());
                    out.add(step);
                }
                TrackEvent::Lost { .. } => unreachable!(),
            }
        }
        let step = dropped_step.unwrap();
        // T-219: the drop first flushes what the resampler holds (up to the pre-drop
        // round(in_pos)), then exactly 30 ms of zeros. 30 ms is below the 40 ms step
        // threshold, yet the fill is exact, not left to the loop.
        let (tail_len, _) = pre_drop;
        assert!(tail_len > 0, "the resampler holds a latent tail");
        assert_eq!(step.pcm.len(), tail_len + 480);
        assert!(step.pcm[tail_len..].iter().all(|x| *x == 0.0));
        assert!(
            step.pcm[..tail_len.saturating_sub(8)]
                .iter()
                .all(|x| *x > 0.4),
            "the pre-drop tail comes first"
        );
        assert_eq!(step.reports, vec![Report::Dropped { blocks: 3, ms: 30 }]);
        // The next block lands where the dropped ones would have ended.
        feed(&mut tl, &mut out, 50, 100, 10, 0.5);
        assert!(
            near(tl.written(), 100 * 16, 160),
            "written {}",
            tl.written()
        );
        assert_eq!(tl.reanchors(), 0);
    }

    /// The converter's input position, rounded: where the drop's silence must start.
    fn in_pos_of(tl: &Timeline) -> usize {
        tl.conv.as_ref().expect("a live converter").in_pos().round() as usize
    }

    #[test]
    fn a_drop_writes_the_resampler_tail_before_its_silence() {
        // 16 kHz: 20 ms of tone, so the sinc delay is the whole latent tail.
        let mut tl = mic();
        let mut out = Out::default();
        feed(&mut tl, &mut out, 0, 20, 10, 0.5);
        let written = usize::try_from(tl.written()).unwrap();
        let end = in_pos_of(&tl);
        let delay = tl.conv.as_ref().unwrap().delay().ceil() as usize;
        assert!(end > written, "the resampler holds a latent tail");

        let step = tl.dropped(3, 30);
        assert_eq!(step.pcm.len(), end - written + 480);
        out.add(step);
        feed(&mut tl, &mut out, 50, 100, 10, 0.0);
        out.add(tl.flush());

        let pcm = &out.pcm;
        // The tail is written first, before any of the silence.
        assert!(
            pcm[written..end - 8].iter().all(|x| (x - 0.5).abs() < 0.1),
            "tail {:?}",
            &pcm[written..end]
        );
        // Then exactly 30 ms of silence from the pre-drop in_pos.
        assert!(pcm[end..end + 480].iter().all(|x| *x == 0.0));
        // No tone fragment after the silence starts (plus the filter delay).
        assert!(
            pcm[end + delay + 2..].iter().all(|x| x.abs() < 0.01),
            "a pre-drop fragment plays after the gap"
        );
        assert!(near(tl.written(), 1_600, 1), "written {}", tl.written());
        assert_eq!(pcm.len() as u64, tl.written());
    }

    #[test]
    fn a_48k_drop_writes_the_fifo_remainder_and_the_tail_before_its_silence() {
        // 15 ms blocks at 48 kHz: one 10 ms chunk runs, 5 ms (80 output samples) stay queued.
        let mut tl = mic();
        let mut out = Out::default();
        let tone = vec![0.5f32; 720];
        out.add(tl.push(&tone, 48_000, 1, ms(0)).unwrap());
        let written = usize::try_from(tl.written()).unwrap();
        let end = in_pos_of(&tl);
        let delay = tl.conv.as_ref().unwrap().delay().ceil() as usize;
        assert!(end >= written + 80, "the fifo and the delay hold a tail");

        let step = tl.dropped(2, 20);
        assert_eq!(step.pcm.len(), end - written + 320);
        out.add(step);
        let quiet = vec![0.0f32; 720];
        for t in [35, 50, 65, 80] {
            out.add(tl.push(&quiet, 48_000, 1, ms(t)).unwrap());
        }
        out.add(tl.flush());

        let pcm = &out.pcm;
        assert!(
            pcm[written..end - 8].iter().all(|x| (x - 0.5).abs() < 0.1),
            "tail {:?}",
            &pcm[written..end]
        );
        assert!(pcm[end..end + 320].iter().all(|x| *x == 0.0));
        assert!(
            pcm[end + delay + 2..].iter().all(|x| x.abs() < 0.01),
            "a pre-drop fragment plays after the gap"
        );
        assert!(near(tl.written(), 1_520, 1), "written {}", tl.written());
        assert_eq!(pcm.len() as u64, tl.written());
    }

    #[test]
    fn a_loss_is_never_dropped_even_when_the_channel_is_full() {
        let (sink, mic_rx, _sys) = ChannelSink::new(1);
        sink.block(Track::Mic, &[0.5; 160], 16_000, 1, ms(0));
        sink.block(Track::Mic, &[0.5; 160], 16_000, 1, ms(10)); // full: dropped
        sink.lost(Track::Mic, LossCause::Invalidated, ms(20));
        let events = drain(&mic_rx);
        assert_eq!(events[0], blk(0));
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, TrackEvent::Lost { .. }))
                .count(),
            1,
            "{events:?}"
        );
        assert!(events.contains(&TrackEvent::Lost {
            cause: LossCause::Invalidated,
            at: ms(20),
            merged: 0,
        }));
        assert!(events.contains(&TrackEvent::Dropped { blocks: 1, ms: 10 }));

        // And through an empty queue.
        let (sink, _mic, sys_rx) = ChannelSink::new(4);
        sink.lost(Track::System, LossCause::NotAvailable, ms(5));
        assert_eq!(
            drain(&sys_rx),
            vec![TrackEvent::Lost {
                cause: LossCause::NotAvailable,
                at: ms(5),
                merged: 0,
            }]
        );
    }

    #[test]
    fn a_loss_kept_in_the_flag_is_delivered_before_the_next_block_once_there_is_room() {
        // T-273 review round 2 #1 (decisions #393 (a)), I7/I9: capacity 2, two blocks queued,
        // the loss does not fit and is kept in the flag. The reader frees one slot, the next
        // block arrives: the loss is delivered first (it is FIFO ahead of that block), and the
        // block that finds the queue full again is counted as a drop, exactly. Today the block
        // goes into the queue ahead of the flag and the loss is read only after it.
        // Bite: `block` not delivering the flag before sending its block; the flag delivered
        // after the block; the block dropped without being counted (the sum check).
        let (sink, mic_rx, _sys) = ChannelSink::new(2);
        sink.block(Track::Mic, &[0.5; 160], 16_000, 1, ms(0));
        sink.block(Track::Mic, &[0.5; 160], 16_000, 1, ms(10));
        sink.lost(Track::Mic, LossCause::Invalidated, ms(20)); // full: the flag
        assert_eq!(mic_rx.try_recv(), Some(blk(0)));
        sink.block(Track::Mic, &[0.5; 160], 16_000, 1, ms(30));
        sink.block(Track::Mic, &[0.5; 160], 16_000, 1, ms(40));
        let events = drain(&mic_rx);
        let lost = TrackEvent::Lost {
            cause: LossCause::Invalidated,
            at: ms(20),
            merged: 0,
        };
        assert_eq!(events[0], blk(1), "{events:?}");
        assert_eq!(
            events[1], lost,
            "the loss comes before any block sent after it: {events:?}"
        );
        assert_eq!(
            events.iter().filter(|e| **e == lost).count(),
            1,
            "{events:?}"
        );
        assert!(!events.contains(&blk(3)), "{events:?}");
        let (mut delivered, mut dropped) = (0u32, 0u32);
        for e in &events {
            match e {
                TrackEvent::Block { .. } => delivered += 1,
                TrackEvent::Dropped { blocks, .. } => dropped += blocks,
                TrackEvent::Lost { .. } => {}
            }
        }
        // blk(0) was read before; 4 blocks were sent in all (the loss is not a block).
        assert_eq!(
            1 + delivered + dropped,
            4,
            "every block is delivered or counted: {events:?}"
        );
    }

    #[test]
    fn a_pending_drop_stays_ahead_of_a_flagged_loss_when_the_flag_is_delivered_by_a_block() {
        // T-273 review round 2 #1: capacity 3 full, a block dropped (pending drop), then the
        // loss kept in the flag; the reader empties the queue and the next block arrives.
        // The drop happened before the loss: it is read first, then the loss, then the
        // block. Today the block is queued first and the flag is read last.
        // Bite: the flag delivered before the pending drop; the flag not delivered by
        // `block`.
        let (sink, mic_rx, _sys) = ChannelSink::new(3);
        for i in 0..4 {
            sink.block(Track::Mic, &[0.5; 160], 16_000, 1, ms(i * 10));
        }
        sink.lost(Track::Mic, LossCause::NotAvailable, ms(40));
        for i in 0..3 {
            assert_eq!(mic_rx.try_recv(), Some(blk(i)));
        }
        sink.block(Track::Mic, &[0.5; 160], 16_000, 1, ms(50));
        assert_eq!(
            drain(&mic_rx),
            vec![
                TrackEvent::Dropped { blocks: 1, ms: 10 },
                TrackEvent::Lost {
                    cause: LossCause::NotAvailable,
                    at: ms(40),
                    merged: 0,
                },
                blk(5),
            ]
        );
    }

    #[test]
    fn a_block_dropped_behind_a_flagged_loss_is_delivered_after_the_loss() {
        // T-273 round 3 (decisions #393 (a)), added by the developer: capacity 1, a block
        // queued, the loss kept in the flag, then a block dropped while the loss still waits.
        // That drop came after the loss, so its `Dropped` must not overtake it (a `Dropped`
        // read first fills its zeros before the loss mark and moves the change). The reader
        // frees the slot, the next block delivers the loss and is itself dropped: the loss,
        // then both drops. Bite: post-loss drops counted with the pending drop older than
        // the loss (one counter).
        let (sink, mic_rx, _sys) = ChannelSink::new(1);
        sink.block(Track::Mic, &[0.5; 160], 16_000, 1, ms(0));
        sink.lost(Track::Mic, LossCause::Invalidated, ms(10)); // full: the flag
        sink.block(Track::Mic, &[0.5; 160], 16_000, 1, ms(20)); // full: behind the loss
        assert_eq!(mic_rx.try_recv(), Some(blk(0)));
        sink.block(Track::Mic, &[0.5; 160], 16_000, 1, ms(30));
        assert_eq!(
            drain(&mic_rx),
            vec![
                TrackEvent::Lost {
                    cause: LossCause::Invalidated,
                    at: ms(10),
                    merged: 0,
                },
                TrackEvent::Dropped { blocks: 2, ms: 20 },
            ]
        );

        // The same when the reader, not a block, takes the flagged loss.
        let (sink, mic_rx, _sys) = ChannelSink::new(1);
        sink.block(Track::Mic, &[0.5; 160], 16_000, 1, ms(0));
        sink.lost(Track::Mic, LossCause::NotAvailable, ms(10));
        sink.block(Track::Mic, &[0.5; 160], 16_000, 1, ms(20));
        assert_eq!(
            drain(&mic_rx),
            vec![
                blk(0),
                TrackEvent::Lost {
                    cause: LossCause::NotAvailable,
                    at: ms(10),
                    merged: 0,
                },
                TrackEvent::Dropped { blocks: 1, ms: 10 },
            ]
        );
    }

    #[test]
    fn two_losses_on_a_full_queue_reach_the_reader_as_one_lost_counting_both() {
        // T-278 (decisions #411): capacity 1, a block fills the queue, a loss is kept in the
        // flag, a second loss finds it there. Neither is lost: the reader gets one `Lost`
        // with the older cause and `at`, and `merged` = 1 (the folded count). Today the
        // second loss overwrites the first: `Lost { Other, 30 ms }`.
        // Bite: the newer pair kept; `merged` not incremented; the second loss dropped.
        let (sink, mic_rx, _sys) = ChannelSink::new(1);
        sink.block(Track::Mic, &[0.5; 160], 16_000, 1, ms(0));
        sink.lost(Track::Mic, LossCause::Invalidated, ms(20));
        sink.lost(Track::Mic, LossCause::Other, ms(30));
        assert_eq!(
            drain(&mic_rx),
            vec![
                blk(0),
                TrackEvent::Lost {
                    cause: LossCause::Invalidated,
                    at: ms(20),
                    merged: 1,
                },
            ]
        );
    }

    #[test]
    fn a_loss_put_back_after_a_newer_one_was_flagged_merges_and_keeps_the_older_pair() {
        // T-278 Acceptance 2 (decisions #411 Q2 (a)): the producer claims the flagged loss
        // (`Lane::claim_lost`: swap the slot empty, returns cause, at and merged count), a
        // concurrent `lost` finds the slot empty and the queue full and flags itself, then
        // the claim is put back (`Lane::put_back_lost(cause, at, merged)`): it merges with
        // what was flagged meanwhile. The older pair survives with `merged` = 1, no mixed
        // (cause, at) pair, and neither loss is gone.
        // Bite: put back by a plain store (the newer loss overwritten); the newer pair
        // kept; `merged` not counted.
        let (sink, mic_rx, _sys) = ChannelSink::new(1);
        sink.block(Track::Mic, &[0.5; 160], 16_000, 1, ms(0));
        sink.lost(Track::Mic, LossCause::Invalidated, ms(20));
        let lane = sink.lane_of(Track::Mic);
        let (cause, at, merged) = lane.claim_lost().expect("a loss is flagged");
        assert_eq!((cause, at, merged), (LossCause::Invalidated, ms(20), 0));
        sink.lost(Track::Mic, LossCause::Other, ms(30));
        lane.put_back_lost(cause, at, merged);
        assert_eq!(
            drain(&mic_rx),
            vec![
                blk(0),
                TrackEvent::Lost {
                    cause: LossCause::Invalidated,
                    at: ms(20),
                    merged: 1,
                },
            ]
        );
    }

    #[test]
    fn three_losses_on_a_full_queue_count_two_merged() {
        // T-278: the count goes on past the first fold. Bite: a flag instead of a count.
        let (sink, mic_rx, _sys) = ChannelSink::new(1);
        sink.block(Track::Mic, &[0.5; 160], 16_000, 1, ms(0));
        sink.lost(Track::Mic, LossCause::NotAvailable, ms(20));
        sink.lost(Track::Mic, LossCause::Other, ms(30));
        sink.lost(Track::Mic, LossCause::Invalidated, ms(40));
        assert_eq!(
            drain(&mic_rx),
            vec![
                blk(0),
                TrackEvent::Lost {
                    cause: LossCause::NotAvailable,
                    at: ms(20),
                    merged: 2,
                },
            ]
        );
    }

    #[test]
    fn the_pending_events_a_track_holds_beyond_its_queue_stay_three() {
        // T-278 Acceptance 4: no new out-of-queue slot. Capacity 1: queue = 1 block; a drop
        // pending (counter), a flagged loss (with a merged second one) and the drops behind
        // it: read as Block, Dropped, Lost, Dropped = capacity + 3.
        let (sink, mic_rx, _sys) = ChannelSink::new(1);
        sink.block(Track::Mic, &[0.5; 160], 16_000, 1, ms(0));
        sink.block(Track::Mic, &[0.5; 160], 16_000, 1, ms(10)); // pending drop
        sink.lost(Track::Mic, LossCause::Invalidated, ms(20));
        sink.lost(Track::Mic, LossCause::Other, ms(30));
        sink.block(Track::Mic, &[0.5; 160], 16_000, 1, ms(40)); // behind the loss
        assert_eq!(
            drain(&mic_rx),
            vec![
                blk(0),
                TrackEvent::Dropped { blocks: 1, ms: 10 },
                TrackEvent::Lost {
                    cause: LossCause::Invalidated,
                    at: ms(20),
                    merged: 1,
                },
                TrackEvent::Dropped { blocks: 1, ms: 10 },
            ]
        );
    }

    #[test]
    fn a_pending_drop_keeps_its_exact_time_over_failed_retries_while_the_channel_stays_full() {
        // T-225 (T-124 r1#3): 100 frames at 44.1 kHz are 2268 us (not a whole ms). Capacity
        // 1 and the queue never drained: the first block fills it, the other 11 are
        // dropped, and each of the last 10 first retries to deliver the pending drop, fails
        // on a full queue and puts it back. The delivered `Dropped.ms` is the rounded sum
        // of the raw time, 11 * 2.268 = 24.9 -> 25 ms; re-adding the already rounded ms on
        // each retry loses 0.268 ms per retry and delivers 22. Bite: `flush_dropped` adding
        // `ms * 1_000` back instead of the raw packed value.
        let (sink, mic_rx, _sys) = ChannelSink::new(1);
        for i in 0..12 {
            sink.block(Track::Mic, &[0.5; 100], 44_100, 1, ms(i * 3));
        }
        let events = drain(&mic_rx);
        assert_eq!(events.len(), 2, "{events:?}");
        assert_eq!(events[1], TrackEvent::Dropped { blocks: 11, ms: 25 });
    }

    // ---- levels (AC-7) -------------------------------------------------------------------

    #[test]
    fn levels_are_one_rms_per_1600_output_samples() {
        let mut tl = mic();
        let mut out = Out::default();
        feed(&mut tl, &mut out, 0, 1_000, 100, 0.5);
        assert_eq!(out.levels.len() as u64, tl.written() / 1_600);
        assert!(out.levels.len() >= 9);
        assert!(
            out.levels[2..].iter().all(|l| (l - 0.5).abs() < 0.02),
            "{:?}",
            out.levels
        );
        assert!(out.levels.iter().all(|l| (0.0..=1.0).contains(l)));
    }

    #[test]
    fn levels_come_at_most_10_times_per_second_whatever_the_block_size() {
        let mut tl = mic();
        let mut out = Out::default();
        feed(&mut tl, &mut out, 0, 3_000, 1, 0.5); // 1 ms blocks: 3000 pushes
        assert!(out.levels.len() <= 30, "{} levels in 3 s", out.levels.len());
        assert_eq!(out.levels.len() as u64, tl.written() / 1_600);
    }

    #[test]
    fn a_lost_track_reads_level_zero() {
        let mut tl = mic();
        let mut out = Out::default();
        out.add(tl.lost(LossCause::Other, ms(0)));
        let step = tl.advance_to(ms(1_000));
        assert!(step.levels.len() >= 9, "{}", step.levels.len());
        assert!(step.levels.iter().all(|l| *l == 0.0));
    }

    // ---- OpenError (design point 8) --------------------------------------------------------

    #[test]
    fn an_open_error_maps_one_to_one_onto_the_refused_reason() {
        assert_eq!(
            RefusedReason::from(OpenError::NoDevice),
            RefusedReason::NoDevice
        );
        assert_eq!(
            RefusedReason::from(OpenError::AccessDenied),
            RefusedReason::AccessDenied
        );
        assert_eq!(RefusedReason::from(OpenError::Busy), RefusedReason::Busy);
        assert_eq!(RefusedReason::from(OpenError::Other), RefusedReason::Other);
    }

    // ---- position_ms (T-149: the gap of a device change) -----------------------------------

    #[test]
    fn position_ms_is_the_stamp_on_the_call_axis_whatever_was_written() {
        // Bite: measured from the clock's zero instead of the call start; the written
        // position instead of the stamp; a stamp before the start wrapping around.
        let mut tl = Timeline::new(Track::System, ms(5_000));
        assert_eq!(tl.position_ms(ms(5_000)), 0);
        assert_eq!(tl.position_ms(ms(6_250)), 1_250);
        assert_eq!(tl.position_ms(CaptureStamp(5_000_999_999)), 0);
        assert_eq!(tl.position_ms(ms(4_000)), 0, "before the start");
        let _ = tl.lost(LossCause::Other, ms(9_000));
        assert_eq!(tl.written(), 64_000);
        assert_eq!(tl.position_ms(ms(7_000)), 2_000, "not the written position");
    }
}
