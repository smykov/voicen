//! T-126 (spec 007 T024): `CallSession` through its public API, over a scripted
//! `TrackSource`, scripted `CallRoots`, the real `CallStore` on temp dirs, a real
//! `Log` and a fake monotonic clock. The pinned API is documented in
//! `tests/call_support/mod.rs`.
//!
//! Rules that bind these tests: F-018 (nothing here races a background thread: the
//! writer thread is held with `pause_writer` or joined by `stop` before an assertion,
//! and waits poll state), F-021 (no wall-clock ceiling: the 10 s reminder runs on the
//! fake monotonic clock), F-024 (every error fake fails exactly one call).
//!
//! "Subtitles-only" (FR-019) is the session state subtitles on, record off. 1a's UI never
//! turns subtitles on, so the session itself is what is tested: a fake subtitle consumer
//! (`call_support::FakeSubtitles`) is fed while nothing reaches the calls root.

mod call_support;
mod common;
mod diag_support;

use std::fs::File;
use std::io;
use std::sync::{Arc, Barrier};
use std::time::{Duration, UNIX_EPOCH};

use call_support::{
    reopened_id, CallRig, Counting, Got, IndicatorCall, ShellCall, Unread, BUDGET, E_NOTFOUND, OS,
};
use serde_json::{json, Value};
use voicen_core::autostart::FakeAutostart;
use voicen_core::call::codec::{scan, OpusOggReader, ReadEnd, TrackDecoder};
use voicen_core::call::indicator::{IndicatorState, IndicatorTick, WarningKind};
use voicen_core::call::session::{CallSettingsPort, Toggled, WriterPause};
use voicen_core::call::subtitles::{feed_channel, FeedItem, FeedReceiver};
use voicen_core::call::CaptureStamp;
use voicen_core::call::{
    CallNotice, CallSource, DeviceEvent, ListState, LossCause, OpenError, RefusedPart,
    RefusedReason, StopReason, Track, TrackDevice,
};
use voicen_core::clock::FakeClock;
use voicen_core::hotkey_registrar::FakeHotkeyRegistrar;
use voicen_core::i18n::{
    text, MessageId, UiLanguage, INDICATOR_REMINDER, WARNING_LOW_DISK, WARNING_MIC_CHANGED,
    WARNING_PROVIDER_NOTICE,
};
use voicen_core::models::FakeDownloadedModels;
use voicen_core::platform::DeviceId;
use voicen_core::secrets::FakeCredentialStore;
use voicen_core::settings::file::FakeSettingsFile;
use voicen_core::settings::roots::{FakeCallRoots, UnwritableReason};
use voicen_core::settings::service::{SettingsDeps, SettingsService, WarnedHostFailed};
use voicen_core::settings::url::{check_base_url, provider_host};
use voicen_core::settings::{defaults, Microphone, Settings as CoreSettings};

fn wait(cond: impl FnMut() -> bool) -> bool {
    common::timing::eventually(BUDGET, cond)
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[track_caller]
fn started(rig: &CallRig, source: CallSource) {
    assert_eq!(
        rig.session.toggle_record(true, source),
        Toggled::Started,
        "premise: the start succeeds"
    );
}

/// Feeds both tracks `from..to` and waits for nothing: `stop` drains.
fn feed(rig: &CallRig, from: u64, to: u64) {
    rig.source.feed_both(from, to, 0.3, 0.1);
}

fn warnings_of(rig: &CallRig) -> Vec<WarningKind> {
    rig.indicator
        .states()
        .last()
        .map(|s| s.warnings.iter().map(|w| w.kind).collect())
        .unwrap_or_default()
}

// ---- off at construction ---------------------------------------------------------------

#[test]
fn off_at_construction() {
    // Acceptance 1 (T024, T025): a new session is off; asking it to stop does nothing
    // and touches no port. Bite: a session constructed recording; a constructor that
    // opens a track, probes the root or pushes an indicator state; a stop that logs or
    // notifies while off.
    let rig = CallRig::new();
    assert!(!rig.session.is_recording());
    assert_eq!(rig.session.try_is_recording(), Some(false));
    assert_eq!(rig.session.next_deadline(), None);
    assert_eq!(
        rig.session.toggle_record(false, CallSource::Tray),
        Toggled::AlreadyOff
    );
    assert!(!rig.session.stop(StopReason::Exit));
    rig.session.tick();
    assert!(rig.source.opens().is_empty());
    assert_eq!(rig.roots.probes(), 0);
    assert!(rig.folders().is_empty());
    assert!(
        rig.indicator.calls().is_empty(),
        "{:?}",
        rig.indicator.calls()
    );
    assert!(rig.shell.calls().is_empty());
    assert!(rig.call_lines().is_empty(), "{:?}", rig.call_lines());
}

// ---- one session under one lock ---------------------------------------------------------

#[test]
fn one_session_for_repeated_on_from_every_source() {
    // Acceptance 2: tray, hotkey and switch all enter toggle_record(on, source); a
    // repeated on, from any source, changes nothing: one capture per track, one
    // folder, one call_started, the indicator and the tray's recording flag set once.
    // The start order is system, mic, root. Bite: a second start (second folder, four
    // opens), a repeated on that re-probes or re-publishes, a start path per source,
    // the root probed before the tracks are open.
    for first in [CallSource::Tray, CallSource::Hotkey, CallSource::Switch] {
        let rig = CallRig::new();
        started(&rig, first);
        for again in [CallSource::Tray, CallSource::Hotkey, CallSource::Switch] {
            assert_eq!(
                rig.session.toggle_record(true, again),
                Toggled::AlreadyOn,
                "{first:?} then {again:?}"
            );
        }
        assert!(rig.session.is_recording());
        assert_eq!(
            rig.source.opens(),
            vec![
                (Track::System, TrackDevice::DefaultOutputLoopback),
                (Track::Mic, TrackDevice::DefaultInput),
            ],
            "{first:?}: one capture per track"
        );
        assert_eq!(rig.source.open_handles(), 2);
        assert_eq!(rig.folders().len(), 1, "{first:?}: one folder");
        assert_eq!(
            *rig.order.lock().expect("order"),
            vec!["open system", "open mic", "probe"],
            "{first:?}: system, then mic, then root"
        );
        assert_eq!(rig.roots.probes(), 1);
        assert_eq!(rig.lines_named("call_started").len(), 1);
        assert!(rig.lines_named("call_refused").is_empty());
        assert_eq!(rig.indicator.recording_flags(), vec![true], "{first:?}");
        assert_eq!(
            rig.indicator.states().len(),
            1,
            "{first:?}: the state is published once per change"
        );
        let requested = rig.lines_named("call_requested");
        let source = match first {
            CallSource::Tray => "tray",
            CallSource::Hotkey => "hotkey",
            CallSource::Switch => "switch",
        };
        assert_eq!(requested[0].get("source"), Some(source));
        assert!(rig.session.stop(StopReason::Exit));
    }
}

#[test]
fn concurrent_starts_give_one_session() {
    // Acceptance 2 "under one lock": eight threads turn record on at once; exactly one
    // gets Started, the others AlreadyOn; one folder, two captures. Bite: a check
    // outside the lock (two folders, four opens), a lock per source.
    let rig = CallRig::new();
    let barrier = Barrier::new(8);
    let results: Vec<Toggled> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|i| {
                let (rig, barrier) = (&rig, &barrier);
                scope.spawn(move || {
                    let source = [CallSource::Tray, CallSource::Hotkey, CallSource::Switch][i % 3];
                    barrier.wait();
                    rig.session.toggle_record(true, source)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("joins"))
            .collect()
    });
    assert_eq!(
        results.iter().filter(|t| **t == Toggled::Started).count(),
        1
    );
    assert_eq!(
        results.iter().filter(|t| **t == Toggled::AlreadyOn).count(),
        7,
        "{results:?}"
    );
    assert_eq!(rig.folders().len(), 1);
    assert_eq!(rig.source.opens().len(), 2);
    assert_eq!(rig.source.open_handles(), 2);
    assert_eq!(rig.lines_named("call_started").len(), 1);
}

#[test]
fn off_then_on_gives_a_second_folder() {
    // Acceptance 2: off closes the call; the next on is a new call in a new folder
    // (same second, so the id carries a suffix). Bite: the first folder reused, a
    // handle left open by the off, the second start refused as AlreadyOn.
    let rig = CallRig::new();
    started(&rig, CallSource::Tray);
    feed(&rig, 0, 400);
    assert_eq!(
        rig.session.toggle_record(false, CallSource::Tray),
        Toggled::Stopped
    );
    assert!(!rig.session.is_recording());
    assert_eq!(rig.source.open_handles(), 0);
    assert_eq!(rig.source.stops(), 2);
    let first = rig.folders();
    assert_eq!(first.len(), 1);
    started(&rig, CallSource::Hotkey);
    let both = rig.folders();
    assert_eq!(both.len(), 2, "{both:?}");
    assert_ne!(both[0], both[1]);
    assert!(both.contains(&first[0]), "the first call is kept");
    assert_eq!(rig.source.open_handles(), 2);
    assert_eq!(rig.source.opens().len(), 4);
    assert_eq!(rig.lines_named("call_started").len(), 2);
    assert_eq!(rig.indicator.recording_flags(), vec![true, false, true]);
    assert!(rig.session.stop(StopReason::Exit));
    assert_eq!(rig.source.open_handles(), 0);
}

#[test]
fn the_selected_microphone_is_opened_by_id() {
    // Acceptance 2 / invariant "mic: Selected(id)": a saved microphone is opened by its
    // id, the loopback is the system track. Bite: the default input opened regardless.
    let rig = CallRig::with(|s| {
        s.calls.warned_hosts = vec!["api.example.com".to_string()];
        s.microphone = Some(Microphone {
            id: "mic-1".to_string(),
            name: "Desk mic".to_string(),
        });
    });
    started(&rig, CallSource::Tray);
    assert_eq!(
        rig.source.opens(),
        vec![
            (Track::System, TrackDevice::DefaultOutputLoopback),
            (
                Track::Mic,
                TrackDevice::Selected(DeviceId("mic-1".to_string()))
            ),
        ]
    );
    assert!(warnings_of(&rig).is_empty(), "{:?}", warnings_of(&rig));
    rig.session.stop(StopReason::Exit);
}

// ---- refusals ---------------------------------------------------------------------------

const OPEN_ERRORS: [(OpenError, RefusedReason, &str); 4] = [
    (OpenError::NoDevice, RefusedReason::NoDevice, "no_device"),
    (
        OpenError::AccessDenied,
        RefusedReason::AccessDenied,
        "access_denied",
    ),
    (OpenError::Busy, RefusedReason::Busy, "busy"),
    (OpenError::Other, RefusedReason::Other, "other"),
];

#[test]
fn a_track_that_fails_to_open_refuses_the_start_and_leaves_nothing() {
    // Acceptance 3 (failure branch): system and mic x no_device / access_denied / busy /
    // other. The start is refused with `call_refused part= reason=`; no handle stays
    // open (what was opened is stopped), no folder exists, the root was never probed
    // when a track failed, the Calls tab is NOT asked for, the indicator never turned on.
    // The fake fails exactly one open (F-024), so the next start succeeds: nothing is
    // left wedged. Bite: a mic failure that leaves the system capture open, a folder
    // made before the tracks, a refusal without a log line or with two, a track refusal
    // that opens the tab, the reason mapped to its neighbour, the part swapped.
    for (track, part, name) in [
        (Track::System, RefusedPart::System, "system"),
        (Track::Mic, RefusedPart::Mic, "mic"),
    ] {
        for (error, reason, reason_name) in OPEN_ERRORS {
            let rig = CallRig::new();
            rig.source.fail_next(track, error);
            let what = format!("{name} {reason_name}");
            assert_eq!(
                rig.session.toggle_record(true, CallSource::Tray),
                Toggled::Refused { part, reason },
                "{what}"
            );
            assert!(!rig.session.is_recording(), "{what}");
            assert_eq!(rig.source.open_handles(), 0, "{what}: nothing left open");
            assert_eq!(
                rig.source.stops(),
                rig.source.opens().len() - 1,
                "{what}: what was opened is stopped"
            );
            assert!(rig.folders().is_empty(), "{what}: no folder");
            assert!(rig.root_files().is_empty(), "{what}: no file");
            assert_eq!(
                rig.roots.probes(),
                0,
                "{what}: the root comes after the tracks"
            );
            let expected_order: &[&str] = match track {
                Track::System => &["open system"],
                Track::Mic => &["open system", "open mic"],
            };
            assert_eq!(*rig.order.lock().expect("order"), expected_order, "{what}");
            let refused = rig.lines_named("call_refused");
            assert_eq!(refused.len(), 1, "{what}: {refused:?}");
            assert_eq!(refused[0].get("part"), Some(name), "{what}");
            assert_eq!(refused[0].get("reason"), Some(reason_name), "{what}");
            assert!(rig.lines_named("call_started").is_empty(), "{what}");
            assert_eq!(
                rig.shell.tab_opens(),
                0,
                "{what}: a track refusal never opens the tab"
            );
            assert!(
                !rig.indicator.recording_flags().contains(&true),
                "{what}: the indicator never turned on"
            );
            assert_eq!(
                rig.session.toggle_record(true, CallSource::Tray),
                Toggled::Started,
                "{what}: the next start works"
            );
            rig.session.stop(StopReason::Exit);
        }
    }
}

#[test]
fn no_devices_gives_system_no_device_and_the_mic_is_not_tried() {
    // Acceptance 3: with no devices at all the first failure is the system track:
    // `part=system reason=no_device`, once, and the mic is never opened (the order is
    // system first). Bite: the mic opened first (part=mic), both failures logged.
    let rig = CallRig::new();
    rig.source.fail_next(Track::System, OpenError::NoDevice);
    rig.source.fail_next(Track::Mic, OpenError::NoDevice);
    assert_eq!(
        rig.session.toggle_record(true, CallSource::Hotkey),
        Toggled::Refused {
            part: RefusedPart::System,
            reason: RefusedReason::NoDevice
        }
    );
    assert_eq!(rig.source.opens().len(), 1);
    assert_eq!(*rig.order.lock().expect("order"), vec!["open system"]);
    let refused = rig.lines_named("call_refused");
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0].get("part"), Some("system"));
    assert_eq!(refused[0].get("reason"), Some("no_device"));
    assert_eq!(rig.shell.tab_opens(), 0);
}

#[test]
fn a_root_refusal_leaves_nothing_and_asks_for_the_calls_tab() {
    // Acceptance 3 + decision #243 D1: every UnwritableReason of the probe refuses the
    // start as part=root, mapped missing -> missing, access_denied -> access_denied,
    // not_a_folder / relative / disk_full -> unwritable, other -> other. The tracks were
    // opened first (system, mic) and are stopped again; no folder; one call_refused
    // line; the Calls tab is asked for exactly once, `missing` included, after the lock.
    // Bite: `missing` not opening the tab, the tab opened twice (per layer), the tab
    // asked for inside the lock, a refusal that keeps the handles, a mapping row
    // swapped, a call_storage_failed line on a probe refusal.
    let table = [
        (UnwritableReason::Missing, RefusedReason::Missing, "missing"),
        (
            UnwritableReason::AccessDenied,
            RefusedReason::AccessDenied,
            "access_denied",
        ),
        (
            UnwritableReason::NotAFolder,
            RefusedReason::Unwritable,
            "unwritable",
        ),
        (
            UnwritableReason::Relative,
            RefusedReason::Unwritable,
            "unwritable",
        ),
        (
            UnwritableReason::DiskFull,
            RefusedReason::Unwritable,
            "unwritable",
        ),
        (UnwritableReason::Other, RefusedReason::Other, "other"),
    ];
    for (probe, reason, name) in table {
        let rig = CallRig::new();
        rig.roots.refuse_next(probe);
        assert_eq!(
            rig.session.toggle_record(true, CallSource::Switch),
            Toggled::Refused {
                part: RefusedPart::Root,
                reason
            },
            "{probe:?}"
        );
        assert!(!rig.session.is_recording(), "{probe:?}");
        assert_eq!(
            *rig.order.lock().expect("order"),
            vec!["open system", "open mic", "probe"],
            "{probe:?}: system, mic, then root"
        );
        assert_eq!(rig.source.open_handles(), 0, "{probe:?}");
        assert_eq!(rig.source.stops(), 2, "{probe:?}");
        assert!(rig.folders().is_empty(), "{probe:?}: no folder");
        assert!(rig.root_files().is_empty(), "{probe:?}: no file");
        let refused = rig.lines_named("call_refused");
        assert_eq!(refused.len(), 1, "{probe:?}: {refused:?}");
        assert_eq!(refused[0].get("part"), Some("root"), "{probe:?}");
        assert_eq!(refused[0].get("reason"), Some(name), "{probe:?}");
        assert!(
            rig.lines_named("call_storage_failed").is_empty(),
            "{probe:?}"
        );
        assert_eq!(rig.shell.tab_opens(), 1, "{probe:?}: the Calls tab, once");
        assert_eq!(
            rig.shell.held_flags(),
            vec![false],
            "{probe:?}: after the lock"
        );
        assert!(
            !rig.indicator.recording_flags().contains(&true),
            "{probe:?}"
        );
        assert_eq!(
            rig.session.toggle_record(true, CallSource::Switch),
            Toggled::Started,
            "{probe:?}: the probe refused exactly once"
        );
        assert_eq!(
            rig.shell.tab_opens(),
            1,
            "{probe:?}: a start does not ask again"
        );
        rig.session.stop(StopReason::Exit);
    }
}

#[test]
fn a_storage_failure_after_the_probe_logs_its_kind_then_refuses_root_other() {
    // Decision #243 D2: CreateError::Storage(kind) logs `call_storage_failed kind=write`
    // (no os code) and then `call_refused part=root reason=other`, in that order, with the
    // Calls tab asked for once. The opener fails exactly one call (F-024): the first
    // track file (n = 1) and the second (n = 2, the first file already made and removed).
    // No folder, no handle. Bite: the storage kind dropped, the order reversed, the
    // refusal mapped to `unwritable`, the tab not opened, the failure swallowed so the
    // call starts without a file (`?` replaced by a default), the folder left behind.
    for n in [1, 2] {
        let rig = CallRig::new();
        rig.opener.fail_nth(n, io::ErrorKind::PermissionDenied);
        assert_eq!(
            rig.session.toggle_record(true, CallSource::Tray),
            Toggled::Refused {
                part: RefusedPart::Root,
                reason: RefusedReason::Other
            },
            "file {n}"
        );
        let lines: Vec<_> = rig
            .call_lines()
            .into_iter()
            .filter(|l| l.head == "call_storage_failed" || l.head == "call_refused")
            .collect();
        let heads: Vec<&str> = lines.iter().map(|l| l.head.as_str()).collect();
        assert_eq!(
            heads,
            vec!["call_storage_failed", "call_refused"],
            "file {n}"
        );
        assert_eq!(lines[0].get("kind"), Some("write"), "file {n}");
        assert_eq!(lines[0].get("os"), None, "file {n}: no os code is known");
        assert_eq!(lines[1].get("part"), Some("root"), "file {n}");
        assert_eq!(lines[1].get("reason"), Some("other"), "file {n}");
        assert!(rig.folders().is_empty(), "file {n}: no folder");
        assert!(rig.root_files().is_empty(), "file {n}: no file");
        assert_eq!(rig.source.open_handles(), 0, "file {n}");
        assert_eq!(rig.shell.tab_opens(), 1, "file {n}: the tab, once");
        assert!(!rig.session.is_recording(), "file {n}");
        assert!(rig.lines_named("call_started").is_empty(), "file {n}");
        assert_eq!(
            rig.session.toggle_record(true, CallSource::Tray),
            Toggled::Started,
            "file {n}: the opener failed exactly once"
        );
        assert_eq!(rig.folders().len(), 1);
        rig.session.stop(StopReason::Exit);
    }
}

// ---- the microphone fallback ------------------------------------------------------------

#[test]
fn a_missing_selected_mic_starts_on_the_default_input_with_mic_changed() {
    // Acceptance 4: the selected mic is gone (NoDevice on Selected), the default input is
    // there: the call starts on DefaultInput and the indicator shows `micChanged` with its
    // catalog text. Bite: no retry (refused), a retry without the warning, the retry
    // on the system track, the warning only in the log.
    let rig = CallRig::with(|s| {
        s.calls.warned_hosts = vec!["api.example.com".to_string()];
        s.microphone = Some(Microphone {
            id: "gone-mic".to_string(),
            name: "Unplugged".to_string(),
        });
    });
    rig.source.fail_next(Track::Mic, OpenError::NoDevice);
    started(&rig, CallSource::Tray);
    assert_eq!(
        rig.source.opens(),
        vec![
            (Track::System, TrackDevice::DefaultOutputLoopback),
            (
                Track::Mic,
                TrackDevice::Selected(DeviceId("gone-mic".to_string()))
            ),
            (Track::Mic, TrackDevice::DefaultInput),
        ]
    );
    assert_eq!(rig.source.open_handles(), 2);
    let state = rig.indicator.states().last().cloned().expect("a state");
    assert!(state.recording);
    assert_eq!(state.warnings.len(), 1, "{:?}", state.warnings);
    assert_eq!(state.warnings[0].kind, WarningKind::MicChanged);
    assert_eq!(
        state.warnings[0].text,
        "Microphone changed to the Windows default"
    );
    assert_eq!(rig.lines_named("call_started").len(), 1);
    assert!(rig.lines_named("call_refused").is_empty());
    rig.session.stop(StopReason::Exit);
}

#[test]
fn the_fallback_is_for_a_missing_mic_only() {
    // Acceptance 4 boundary: busy / access_denied on the selected mic is a refusal, not
    // a retry on the default input; and a default input that is missing too refuses with
    // part=mic reason=no_device and no warning. Bite: a retry on every error, a retry
    // whose failure is swallowed into a start with one track.
    for error in [OpenError::Busy, OpenError::AccessDenied] {
        let rig = CallRig::with(|s| {
            s.microphone = Some(Microphone {
                id: "busy-mic".to_string(),
                name: "Busy".to_string(),
            });
        });
        rig.source.fail_next(Track::Mic, error);
        assert!(matches!(
            rig.session.toggle_record(true, CallSource::Tray),
            Toggled::Refused {
                part: RefusedPart::Mic,
                ..
            }
        ));
        assert_eq!(rig.source.opens().len(), 2, "{error:?}: no second try");
        assert_eq!(rig.source.open_handles(), 0, "{error:?}");
    }
    let rig = CallRig::with(|s| {
        s.microphone = Some(Microphone {
            id: "gone-mic".to_string(),
            name: "Unplugged".to_string(),
        });
    });
    rig.source.fail_next(Track::Mic, OpenError::NoDevice);
    rig.source.fail_next(Track::Mic, OpenError::NoDevice);
    assert_eq!(
        rig.session.toggle_record(true, CallSource::Tray),
        Toggled::Refused {
            part: RefusedPart::Mic,
            reason: RefusedReason::NoDevice
        }
    );
    assert_eq!(rig.source.open_handles(), 0);
    assert!(rig.folders().is_empty());
    assert!(rig.indicator.states().iter().all(|s| s.warnings.is_empty()));
    let refused = rig.lines_named("call_refused");
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0].get("part"), Some("mic"));
}

// ---- subtitles-only ---------------------------------------------------------------------

/// The 16 kHz samples `feed_both(from, to, ..)` delivers per track (20 ms = 320 samples).
fn fed(from: u64, to: u64) -> usize {
    usize::try_from((to - from) / 20 * 320).expect("fits")
}

fn consumer_has(rig: &CallRig, samples: usize) -> bool {
    wait(|| {
        rig.subtitles.samples(Track::Mic) == samples
            && rig.subtitles.samples(Track::System) == samples
    })
}

/// Every file under the root with its bytes, sorted.
fn root_snapshot(rig: &CallRig) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut all: Vec<_> = rig
        .root_files()
        .into_iter()
        .map(|p| {
            let bytes = std::fs::read(&p).expect("readable");
            (p, bytes)
        })
        .collect();
    all.sort();
    all
}

#[test]
fn subtitles_only_writes_nothing() {
    // Acceptance 5 (FR-019, I3): subtitles on, record off. The captures are open and the
    // fake consumer receives the audio of both tracks, while nothing reaches the root:
    // no probe, no folder, no file, no call_* line, the recording indicator never on.
    // A tick and a clock move change nothing. Turning subtitles off closes the captures
    // and the consumer gets no more. Bite: a subtitles-on path that calls CallStore or
    // the probe, a tick or an off that writes meta, a consumer that is never fed, a
    // second open on the repeated on, captures left open by the off.
    let rig = CallRig::new();
    assert_eq!(
        rig.session.toggle_subtitles(true, CallSource::Switch),
        Toggled::Started
    );
    assert!(rig.session.is_subtitles());
    assert!(!rig.session.is_recording());
    assert_eq!(rig.source.open_handles(), 2);
    assert_eq!(
        *rig.order.lock().expect("order"),
        ["open system", "open mic"],
        "two captures, no probe"
    );
    rig.source.feed_both(0, 400, 0.3, 0.1);
    assert!(
        consumer_has(&rig, fed(0, 400)),
        "the consumer gets both tracks"
    );
    assert_eq!(
        rig.session.toggle_subtitles(true, CallSource::Hotkey),
        Toggled::AlreadyOn
    );
    assert_eq!(rig.source.opens().len(), 2, "a repeated on opens nothing");
    rig.mono.advance(ms(30_000));
    rig.session.tick();

    let no_disk = |what: &str| {
        assert!(
            rig.root_files().is_empty(),
            "{what}: {:?}",
            rig.root_files()
        );
        assert!(rig.folders().is_empty(), "{what}");
        assert_eq!(rig.roots.probes(), 0, "{what}");
        assert!(
            !rig.root
                .parent()
                .expect("parent")
                .join("default-calls")
                .exists(),
            "{what}"
        );
        assert!(
            rig.call_lines().is_empty(),
            "{what}: {:?}",
            rig.call_lines()
        );
        assert!(
            !rig.indicator.recording_flags().contains(&true),
            "{what}: the indicator shows no recording"
        );
        assert_eq!(rig.shell.tab_opens(), 0, "{what}");
    };
    no_disk("while subtitles run");

    assert_eq!(
        rig.session.toggle_subtitles(false, CallSource::Switch),
        Toggled::Stopped
    );
    assert!(!rig.session.is_subtitles());
    assert_eq!(rig.source.open_handles(), 0);
    assert_eq!(rig.source.stops(), 2);
    assert_eq!(
        rig.session.toggle_subtitles(false, CallSource::Switch),
        Toggled::AlreadyOff
    );
    assert_eq!(rig.subtitles.samples(Track::Mic), fed(0, 400));
    assert_eq!(rig.subtitles.samples(Track::System), fed(0, 400));
    no_disk("after subtitles are off");
}

#[test]
fn a_subtitles_start_that_cannot_open_a_track_is_refused_and_leaves_nothing() {
    // Acceptance 5 failure branch: the system capture, then the mic capture, fails to
    // open once (F-024). The toggle is Refused at that part, subtitles stay off, what
    // was opened is stopped, nothing is written; the next toggle works. Bite: a refusal
    // swallowed into Started, the system capture left open after a mic failure, the flag
    // set before the opens.
    for (track, part, name) in [
        (Track::System, RefusedPart::System, "system"),
        (Track::Mic, RefusedPart::Mic, "mic"),
    ] {
        let rig = CallRig::new();
        rig.source.fail_next(track, OpenError::Busy);
        assert_eq!(
            rig.session.toggle_subtitles(true, CallSource::Switch),
            Toggled::Refused {
                part,
                reason: RefusedReason::Busy
            },
            "{name}"
        );
        assert!(!rig.session.is_subtitles(), "{name}");
        assert_eq!(rig.source.open_handles(), 0, "{name}");
        assert!(rig.root_files().is_empty(), "{name}");
        assert_eq!(rig.roots.probes(), 0, "{name}");
        assert_eq!(
            rig.session.toggle_subtitles(true, CallSource::Switch),
            Toggled::Started,
            "{name}: the next toggle works"
        );
        assert_eq!(
            rig.session.toggle_subtitles(false, CallSource::Switch),
            Toggled::Stopped
        );
    }
}

#[test]
fn record_shares_the_captures_of_running_subtitles_and_survives_their_record_off() {
    // FR-019 / FR-37: subtitles on, then record on, then record off, then subtitles off.
    // Record on opens nothing new (one capture per track) and makes one folder; record
    // off finishes the folder (readable, ready-to-transcribe) while the captures stay
    // open and keep feeding the consumer; nothing is written after the record off; the
    // consumer never misses a block across the transitions. Bite: a second open on
    // record on, captures closed by the record off, the consumer cut at record on or
    // off, blocks written after record off, a record-off that leaves the folder open.
    let rig = CallRig::new();
    rig.session.toggle_subtitles(true, CallSource::Switch);
    rig.source.feed_both(0, 200, 0.3, 0.1);
    assert!(consumer_has(&rig, fed(0, 200)));

    started(&rig, CallSource::Tray);
    assert_eq!(rig.source.opens().len(), 2, "no second open");
    assert_eq!(rig.source.open_handles(), 2);
    assert_eq!(rig.folders().len(), 1);
    assert_eq!(rig.roots.probes(), 1);
    assert!(rig.session.is_recording() && rig.session.is_subtitles());
    rig.source.feed_both(200, 400, 0.3, 0.1);
    assert!(consumer_has(&rig, fed(0, 400)));

    rig.mono.advance(ms(400));
    assert_eq!(
        rig.session.toggle_record(false, CallSource::Tray),
        Toggled::Stopped
    );
    assert!(!rig.session.is_recording());
    assert!(rig.session.is_subtitles(), "record off leaves subtitles on");
    assert_eq!(rig.source.open_handles(), 2, "the captures stay open");
    assert_eq!(rig.source.stops(), 0);
    assert_eq!(rig.only_meta()["state"], json!("ready-to-transcribe"));
    for file in ["mic.opus", "system.opus"] {
        let path = rig.folders()[0].join(file);
        let scanned = scan(File::open(&path).expect(file)).expect("a readable track");
        assert_eq!(scanned.end, ReadEnd::Complete, "{file} is finished");
    }
    assert_eq!(rig.lines_named("call_stopped").len(), 1);
    let after_stop = root_snapshot(&rig);

    rig.source.feed_both(400, 600, 0.3, 0.1);
    assert!(
        consumer_has(&rig, fed(0, 600)),
        "the consumer keeps getting audio"
    );
    assert_eq!(
        rig.session.toggle_subtitles(false, CallSource::Switch),
        Toggled::Stopped
    );
    assert_eq!(rig.source.open_handles(), 0);
    assert_eq!(rig.source.stops(), 2);
    assert_eq!(
        root_snapshot(&rig),
        after_stop,
        "nothing is written after the record off"
    );
    assert_eq!(rig.folders().len(), 1);
    assert_eq!(rig.subtitles.samples(Track::Mic), fed(0, 600));
    assert_eq!(rig.subtitles.samples(Track::System), fed(0, 600));
    // The contract fixes `call_started ... subtitles=0` for 1a (core-call.md); whether a
    // start with subtitles on says 1 is not decided there, so only the count is pinned.
    assert_eq!(rig.lines_named("call_started").len(), 1);
}

#[test]
fn subtitles_off_while_recording_keeps_the_call_and_the_consumer_stops() {
    // Record on, subtitles on then off: the call goes on, one folder, the captures stay
    // open, the consumer receives nothing after the off, and the call is still written
    // in full. A record-only call never feeds the consumer. Bite: captures closed by the
    // subtitles off, the consumer fed while subtitles is off (also from a record-only
    // start), the call stopped by the subtitles off.
    let plain = CallRig::new();
    started(&plain, CallSource::Tray);
    feed(&plain, 0, 400);
    plain.session.stop(StopReason::User);
    assert_eq!(
        plain.subtitles.calls(),
        0,
        "a record-only call feeds nobody"
    );

    let rig = CallRig::new();
    rig.session.toggle_subtitles(true, CallSource::Switch);
    started(&rig, CallSource::Tray);
    rig.source.feed_both(0, 200, 0.3, 0.1);
    assert!(consumer_has(&rig, fed(0, 200)), "fed while subtitles is on");
    assert_eq!(
        rig.session.toggle_subtitles(false, CallSource::Switch),
        Toggled::Stopped
    );
    assert!(rig.session.is_recording());
    assert_eq!(rig.source.opens().len(), 2);
    assert_eq!(rig.source.open_handles(), 2);
    rig.source.feed_both(200, 600, 0.3, 0.1);
    rig.mono.advance(ms(600));
    assert!(rig.session.stop(StopReason::User));
    assert_eq!(rig.subtitles.samples(Track::Mic), fed(0, 200));
    assert_eq!(rig.subtitles.samples(Track::System), fed(0, 200));
    let scanned = scan(File::open(rig.folders()[0].join("mic.opus")).expect("mic")).expect("scan");
    assert_eq!(scanned.end, ReadEnd::Complete);
    assert!(
        scanned.duration_48k >= 48_000 * 3 / 5,
        "the call kept all 600 ms: {}",
        scanned.duration_48k
    );
}

#[test]
fn subtitles_and_record_toggle_independently_under_one_lock() {
    // The two toggles never change each other's state, and raced against each other
    // they still give one capture per track and one folder. Bite: record off that turns
    // subtitles off (or the reverse), a lock per toggle (two opens per track, two
    // folders), a subtitles toggle that ignores the record state.
    let rig = CallRig::new();
    let states = |r: bool, s: bool, what: &str| {
        assert_eq!(rig.session.is_recording(), r, "{what}: record");
        assert_eq!(rig.session.is_subtitles(), s, "{what}: subtitles");
    };
    states(false, false, "start");
    started(&rig, CallSource::Tray);
    states(true, false, "record on");
    rig.session.toggle_subtitles(true, CallSource::Switch);
    states(true, true, "subtitles on");
    // Subtitles turned on over a running recording feed the consumer too (bite: the
    // running writer never told to start the feed; mutant 50).
    rig.source.feed_both(0, 200, 0.3, 0.1);
    assert!(
        consumer_has(&rig, fed(0, 200)),
        "subtitles on during a recording feed the consumer"
    );
    rig.session.toggle_subtitles(false, CallSource::Switch);
    states(true, false, "subtitles off");
    rig.session.toggle_subtitles(true, CallSource::Switch);
    rig.session.toggle_record(false, CallSource::Tray);
    states(false, true, "record off");
    rig.session.toggle_subtitles(false, CallSource::Switch);
    states(false, false, "both off");
    assert_eq!(rig.source.open_handles(), 0);

    let rig = CallRig::new();
    let barrier = Barrier::new(8);
    let results: Vec<(bool, Toggled)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|i| {
                let (rig, barrier) = (&rig, &barrier);
                scope.spawn(move || {
                    barrier.wait();
                    if i % 2 == 0 {
                        (true, rig.session.toggle_record(true, CallSource::Tray))
                    } else {
                        (
                            false,
                            rig.session.toggle_subtitles(true, CallSource::Switch),
                        )
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("joins"))
            .collect()
    });
    for record in [true, false] {
        let of: Vec<Toggled> = results
            .iter()
            .filter(|(r, _)| *r == record)
            .map(|(_, t)| *t)
            .collect();
        assert_eq!(
            of.iter().filter(|t| **t == Toggled::Started).count()
                + of.iter().filter(|t| **t == Toggled::AlreadyOn).count(),
            4,
            "record={record}: {of:?}"
        );
        assert!(
            of.iter().filter(|t| **t == Toggled::Started).count() <= 1,
            "record={record}: {of:?}"
        );
    }
    assert!(rig.session.is_recording() && rig.session.is_subtitles());
    assert_eq!(rig.source.opens().len(), 2, "one capture per track");
    assert_eq!(rig.source.open_handles(), 2);
    assert_eq!(rig.folders().len(), 1);
    assert_eq!(rig.lines_named("call_started").len(), 1);
}

#[test]
fn a_session_that_is_off_writes_nothing() {
    // Acceptance 5 (FR-019, I3): with record off nothing reaches the disk, whatever else
    // the session is asked: a stop, a tick, a clock move, a settings change, a turn-off.
    // The calls root stays empty, the default root is never created, the probe is never
    // run, no track is opened. Bite: a folder or meta created at construction or at
    // the first tick, a probe on every call.
    let rig = CallRig::new();
    rig.mono.advance(ms(30_000));
    rig.session.tick();
    rig.port.edit(|s| s.calls.reminder = false);
    assert_eq!(
        rig.session.toggle_record(false, CallSource::Hotkey),
        Toggled::AlreadyOff
    );
    rig.session.stop(StopReason::User);
    assert!(rig.root_files().is_empty(), "{:?}", rig.root_files());
    assert!(rig.folders().is_empty());
    assert!(!rig
        .root
        .parent()
        .expect("parent")
        .join("default-calls")
        .exists());
    assert_eq!(rig.roots.probes(), 0);
    assert!(rig.source.opens().is_empty());
    assert!(rig.call_lines().is_empty());
    assert!(rig.indicator.calls().is_empty());
}

// ---- stop -------------------------------------------------------------------------------

#[test]
fn stop_closes_both_files_readable_and_reports_it() {
    // Acceptance 6: stop closes both files readable (the Ogg scan ends Complete, with
    // audio), writes meta.json `ready-to-transcribe` with the stop reason, ended_at and
    // the duration, emits `call_saved_transcribing` after the lock, and logs `call_stopped`
    // with the byte counts of the two files. Bite: a file not finished (Truncated), meta
    // left `recording`, byte counts 0 or swapped, no notice, the notice before the
    // indicator is off, the capture left open.
    for (how, reason, name) in [
        (Some(CallSource::Tray), StopReason::User, "user"),
        (Some(CallSource::Hotkey), StopReason::Hotkey, "hotkey"),
        (None, StopReason::Exit, "exit"),
        (None, StopReason::Sleep, "sleep"),
    ] {
        let rig = CallRig::new();
        started(&rig, CallSource::Tray);
        feed(&rig, 0, 2000);
        rig.mono.advance(ms(2000));
        match how {
            Some(source) => assert_eq!(
                rig.session.toggle_record(false, source),
                Toggled::Stopped,
                "{name}"
            ),
            None => assert!(rig.session.stop(reason), "{name}"),
        }
        assert!(!rig.session.is_recording(), "{name}");
        assert_eq!(rig.source.open_handles(), 0, "{name}");
        assert_eq!(rig.source.stops(), 2, "{name}");

        let folders = rig.folders();
        assert_eq!(folders.len(), 1, "{name}");
        let dir = &folders[0];
        let mut sizes = Vec::new();
        for file in ["mic.opus", "system.opus"] {
            let path = dir.join(file);
            let scanned = scan(File::open(&path).expect(file)).expect("a readable track");
            assert_eq!(scanned.end, ReadEnd::Complete, "{name}: {file} is finished");
            assert!(
                scanned.duration_48k > 48_000 * 3 / 2,
                "{name}: {file} holds the audio: {}",
                scanned.duration_48k
            );
            sizes.push(std::fs::metadata(&path).expect("size").len());
        }
        assert!(sizes.iter().all(|s| *s > 0));
        let meta: Value =
            serde_json::from_slice(&std::fs::read(dir.join("meta.json")).expect("meta.json"))
                .expect("json");
        assert_eq!(meta["state"], json!("ready-to-transcribe"), "{name}");
        assert_eq!(meta["stop_reason"], json!(name), "{name}");
        assert!(meta["ended_at"].is_string(), "{name}: {meta}");
        let duration = meta["duration_ms"].as_u64().expect("a duration");
        assert!((1_500..=2_500).contains(&duration), "{name}: {duration}");
        assert!(!dir.join("meta.json.tmp").exists(), "{name}");

        let stopped = rig.lines_named("call_stopped");
        assert_eq!(stopped.len(), 1, "{name}");
        assert_eq!(stopped[0].get("reason"), Some(name), "{name}");
        assert_eq!(
            stopped[0].get("duration_ms"),
            Some(duration.to_string().as_str())
        );
        assert_eq!(
            stopped[0].get("mic_bytes"),
            Some(sizes[0].to_string().as_str()),
            "{name}"
        );
        assert_eq!(
            stopped[0].get("system_bytes"),
            Some(sizes[1].to_string().as_str()),
            "{name}"
        );
        let heads: Vec<String> = rig.call_lines().into_iter().map(|l| l.head).collect();
        let started_at = heads
            .iter()
            .position(|h| h == "call_started")
            .expect("started");
        let stopped_at = heads
            .iter()
            .position(|h| h == "call_stopped")
            .expect("stopped");
        assert!(started_at < stopped_at, "{name}: {heads:?}");

        // T-145 D1: a Sleep stop reports `Stopped{Sleep}` (shown on wake), not
        // `CallSavedTranscribing`.
        let expected = if reason == StopReason::Sleep {
            CallNotice::Stopped {
                reason: StopReason::Sleep,
            }
        } else {
            CallNotice::CallSavedTranscribing
        };
        assert_eq!(
            rig.shell.calls(),
            vec![ShellCall::Notice(expected)],
            "{name}"
        );
        assert_eq!(
            rig.shell.held_flags(),
            vec![false],
            "{name}: after the lock"
        );
        assert_eq!(rig.indicator.recording_flags(), vec![true, false], "{name}");
        assert_eq!(
            rig.indicator.states().last(),
            Some(&IndicatorState::idle(UiLanguage::En)),
            "{name}"
        );
    }
}

// ---- the indicator inside the lock ------------------------------------------------------

#[test]
fn indicator_changes_inside_the_lock_and_shell_requests_after_it() {
    // Acceptance 7 (I4): every set_state / set_tick / set_call_recording runs while the
    // session lock is held (the fake asks `try_is_recording`, which answers None under
    // the lock), on the start, the tick (writer thread) and the stop; the shell's notice
    // runs with the lock released. A tick carries the levels of the audio: the mic loud,
    // the system quiet. Bite: an indicator call after unlock (the held flag false), a
    // shell call inside the lock, ticks published from the writer without the lock, a
    // tick that swaps the tracks' levels, no tick at all.
    let rig = CallRig::new();
    // Subtitles on: the consumer's sample counts prove what the writer handled (`drained`).
    rig.session.toggle_subtitles(true, CallSource::Switch);
    started(&rig, CallSource::Tray);
    assert!(
        rig.session.try_is_recording().is_some(),
        "the lock is free between calls"
    );
    // F-031: a tick proves only that one block of one track was handled after a 100 ms
    // mono step, and the writer empties one track's channel before it reads the other, so
    // a tick is never the proof that the mic lane was read. Feed one 200 ms span (10 blocks
    // per track, under the 64-slot capacity: no drop), wait until the writer has handled
    // all of it on both tracks, then take the tick that follows (no loop, no tick count).
    let both = [Track::Mic, Track::System];
    rig.source.feed_both(0, 200, 0.5, 0.0);
    rig.source.set_stamp_ms(200);
    drained(&rig, &both, 200);
    let tick = barrier(&rig, &[(Track::Mic, 0.5), (Track::System, 0.0)], 200);
    assert!(
        tick.mic_level > 0.1 && tick.system_level < 0.01,
        "the mic loud, the system quiet: {:?}",
        rig.indicator.ticks()
    );
    rig.session.stop(StopReason::User);
    let flags = rig.indicator.held_flags();
    assert!(flags.len() >= 4, "{:?}", rig.indicator.calls());
    assert!(
        flags.iter().all(|held| *held),
        "an indicator call ran outside the lock: {:?}",
        rig.indicator.calls()
    );
    assert!(
        rig.shell.held_flags().iter().all(|held| !held),
        "{:?}",
        rig.shell.calls()
    );
    assert!(!rig.shell.calls().is_empty());
    assert!(rig.session.try_is_recording().is_some());
}

/// T-144: while a call records, the shell's timer always has a deadline, never more than
/// 10 s ahead (the disk poll and the 4 h limit are decided in `tick`).
fn due_within_10s(rig: &CallRig) {
    let due = rig
        .session
        .next_deadline()
        .expect("a deadline is due while a call records");
    assert!(
        due <= rig.mono.read() + ms(10_000),
        "the deadline is at most 10 s ahead"
    );
}

#[test]
fn the_reminder_shows_for_10_seconds_at_each_start() {
    // Acceptance 7: the reminder and the headphones hint show from the start until
    // start + 10 s on the monotonic clock, then one state hides them; a next start shows
    // them again. `next_deadline` is the end of the reminder (the shell's timer) and
    // `tick` applies it. Bite: 9 s or 11 s, a state republished at every tick, the
    // deadline kept after expiry, the reminder shown only at the first start, texts kept
    // while hidden.
    let rig = CallRig::new();
    started(&rig, CallSource::Tray);
    let first = rig.indicator.states();
    assert_eq!(first.len(), 1);
    assert!(first[0].recording && first[0].reminder_visible);
    assert_eq!(
        first[0].reminder_text,
        "Tell the other party the call is being recorded"
    );
    assert_eq!(first[0].headphones_hint, "Better with headphones");
    due_within_10s(&rig);

    rig.mono.advance(ms(9_999));
    rig.session.tick();
    assert_eq!(
        rig.indicator.states().len(),
        1,
        "nothing changes before 10 s"
    );
    due_within_10s(&rig);

    rig.mono.advance(ms(1));
    rig.session.tick();
    let after = rig.indicator.states();
    assert_eq!(after.len(), 2, "{after:?}");
    assert!(after[1].recording && !after[1].reminder_visible);
    assert_eq!(after[1].reminder_text, "");
    assert_eq!(after[1].headphones_hint, "");
    due_within_10s(&rig);
    assert!(
        rig.indicator.held_flags().iter().all(|held| *held),
        "the expiry state is published inside the session lock: {:?}",
        rig.indicator.calls()
    );
    rig.session.tick();
    assert_eq!(
        rig.indicator.states().len(),
        2,
        "the expiry is published once"
    );

    rig.session.stop(StopReason::User);
    started(&rig, CallSource::Hotkey);
    let again = rig.indicator.states();
    let last = again.last().expect("a state");
    assert!(
        last.recording && last.reminder_visible,
        "shown again at the next start"
    );
    due_within_10s(&rig);
    rig.session.stop(StopReason::User);
    assert_eq!(
        rig.session.next_deadline(),
        None,
        "no deadline once the call is off"
    );
}

#[test]
fn the_reminder_is_not_shown_at_all_when_it_is_off() {
    // Acceptance 7: `calls.reminder` off -> the state at the start has neither the
    // reminder nor the hint (empty texts), no deadline is due, a tick changes nothing.
    // Bite: the setting ignored, texts filled with the flag false, a deadline armed.
    let rig = CallRig::with(|s| s.calls.reminder = false);
    started(&rig, CallSource::Tray);
    let states = rig.indicator.states();
    assert_eq!(states.len(), 1);
    assert!(states[0].recording && !states[0].reminder_visible);
    assert_eq!(states[0].reminder_text, "");
    assert_eq!(states[0].headphones_hint, "");
    due_within_10s(&rig);
    rig.mono.advance(ms(60_000));
    rig.session.tick();
    assert_eq!(rig.indicator.states().len(), 1);
    rig.session.stop(StopReason::User);
}

#[test]
fn a_settings_language_change_mid_call_keeps_the_call_language() {
    // T-204 (decision #256), Acceptance 1-3 and the failure branch: while a call records,
    // every published state carries the call's language (the settings language at the start)
    // and its Rust-rendered texts are in that language, whatever the settings say later;
    // the idle state published at the stop carries the settings language of that moment.
    // Bite: `Call::state()` reading the settings snapshot's language, a state built with
    // the wrong language, `idle` given the call's language or a fixed one, a missing field.
    let rig = CallRig::with(|s| {
        s.ui_language = UiLanguage::En;
        s.calls.reminder = true;
    });
    started(&rig, CallSource::Tray);
    let first = rig.indicator.states();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].lang, UiLanguage::En);
    assert!(first[0].reminder_visible, "the reminder is on");
    let notice_id = first[0]
        .warnings
        .iter()
        .find(|w| w.kind == WarningKind::ProviderNotice)
        .map(|w| w.id)
        .expect("a non-loopback provider lists its notice");

    rig.port.edit(|s| s.ui_language = UiLanguage::Ru);

    // Republish 1: a dismiss (the reminder still shows, the notice goes).
    assert!(rig.session.dismiss_warning(notice_id));
    // Republish 2: the reminder ends on the fake mono clock.
    rig.mono.advance(ms(10_000));
    rig.session.tick();

    let during = rig.indicator.states();
    assert!(during.len() >= 3, "two republishes happened: {during:?}");
    for (i, state) in during.iter().enumerate() {
        assert!(state.recording, "state {i}");
        assert_eq!(state.lang, UiLanguage::En, "state {i}: {state:?}");
    }
    assert_eq!(
        during[0].reminder_text,
        "Tell the other party the call is being recorded"
    );
    assert_eq!(
        during[1].reminder_text, "Tell the other party the call is being recorded",
        "the republish after the settings change is still English"
    );
    assert_eq!(
        during[0].warnings[0].text,
        "The other party's audio goes to provider api.example.com"
    );
    let ended = during.last().expect("a state");
    assert!(!ended.reminder_visible, "the reminder ended");

    rig.session.stop(StopReason::User);
    assert_eq!(
        rig.indicator.states().last(),
        Some(&IndicatorState::idle(UiLanguage::Ru)),
        "idle carries the settings language read at the stop"
    );
}

/// The states published while `kind` is listed, the first of which is the republish that
/// raised it. Found by kind, so a missing republish fails here and not on an index.
#[track_caller]
fn states_listing(rig: &CallRig, kind: WarningKind) -> Vec<IndicatorState> {
    let found: Vec<IndicatorState> = rig
        .indicator
        .states()
        .into_iter()
        .filter(|s| s.warnings.iter().any(|w| w.kind == kind))
        .collect();
    assert!(!found.is_empty(), "a state lists {kind:?}");
    found
}

#[track_caller]
fn assert_call_language(rig: &CallRig, kind: WarningKind, id: MessageId, lang: UiLanguage) {
    let other = match lang {
        UiLanguage::En => UiLanguage::Ru,
        UiLanguage::Ru => UiLanguage::En,
    };
    assert_ne!(
        text(lang, id, &[]),
        text(other, id, &[]),
        "premise: the two texts differ"
    );
    for state in states_listing(rig, kind) {
        assert_eq!(state.lang, lang, "{kind:?}: {state:?}");
        let warning = state
            .warnings
            .iter()
            .find(|w| w.kind == kind)
            .expect("listed");
        assert_eq!(warning.text, text(lang, id, &[]), "{kind:?}: {state:?}");
    }
}

#[test]
fn a_low_disk_warning_after_a_settings_language_change_keeps_the_call_language() {
    // T-204 (validation r1, O3): the low-disk raise of the free-space poll is one of the
    // five publishers of a recording state; after a mid-call switch to Ru its state still
    // carries the call's language (En) and the English warning text.
    // Bite: the poll's republish reading the settings snapshot's language.
    let rig = CallRig::with(|s| s.ui_language = UiLanguage::En);
    started(&rig, CallSource::Tray);
    feed(&rig, 0, 2_000);
    rig.port.edit(|s| s.ui_language = UiLanguage::Ru);
    rig.disk.set_free(900 * call_support::MB);
    tick_secs(&rig, 25);
    assert!(rig.session.is_recording());
    assert_call_language(&rig, WarningKind::LowDisk, WARNING_LOW_DISK, UiLanguage::En);
    for state in rig.indicator.states() {
        assert_eq!(state.lang, UiLanguage::En, "{state:?}");
    }
    rig.session.stop(StopReason::User);
}

#[test]
fn a_writer_warning_after_a_settings_language_change_keeps_the_call_language() {
    // T-204 (validation r1, O4): the writer's pending-warning flush republishes the state
    // under the session lock; after a mid-call switch to Ru the state listing the
    // mic-changed warning carries lang En and the English text.
    // Bite: the flush publishing another `lang` than `Call.lang` (a fixed Ru, the settings).
    let rig = CallRig::with_capacity(1_024, |s| {
        quiet_with_mic(s);
        s.ui_language = UiLanguage::En;
    });
    started(&rig, CallSource::Tray);
    feed(&rig, 0, 1_000);
    rig.source.set_stamp_ms(1_000);
    rig.port.edit(|s| s.ui_language = UiLanguage::Ru);
    rig.devices
        .push(DeviceEvent::DeviceRemoved(DeviceId("mic-1".to_string())));
    assert!(
        wait(|| rig.source.ok_opens(Track::Mic) == 2),
        "the mic is reopened"
    );
    rig.source.feed(Track::Mic, 1_200, 1_400, 0.3);
    assert!(
        wait(|| kind_count(&rig, WarningKind::MicChanged) == 1),
        "the notice is shown: {:?}",
        warnings_of(&rig)
    );
    rig.session.stop(StopReason::User);
    assert_call_language(
        &rig,
        WarningKind::MicChanged,
        WARNING_MIC_CHANGED,
        UiLanguage::En,
    );
    let during: Vec<IndicatorState> = rig
        .indicator
        .states()
        .into_iter()
        .filter(|s| s.recording)
        .collect();
    for state in during {
        assert_eq!(state.lang, UiLanguage::En, "{state:?}");
    }
}

#[test]
fn a_call_started_in_russian_publishes_russian_states() {
    // T-204 (validation r1, O5): the call's language is the settings language at the start;
    // a call started with `ui_language = Ru` carries Ru in its first state, with the
    // Russian texts, and the idle state after the stop carries Ru too.
    // Bite: `begin_call` fixing the call's language to En.
    let rig = CallRig::with(|s| s.ui_language = UiLanguage::Ru);
    started(&rig, CallSource::Tray);
    let first = rig.indicator.states();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].lang, UiLanguage::Ru);
    assert_eq!(
        first[0].reminder_text,
        text(UiLanguage::Ru, INDICATOR_REMINDER, &[])
    );
    assert_ne!(
        first[0].reminder_text,
        text(UiLanguage::En, INDICATOR_REMINDER, &[]),
        "premise: the two texts differ"
    );
    assert_eq!(
        first[0].warnings[0].text,
        text(
            UiLanguage::Ru,
            WARNING_PROVIDER_NOTICE,
            &[("host", "api.example.com")]
        ),
        "the provider notice is Russian too"
    );
    rig.session.stop(StopReason::User);
    assert_eq!(
        rig.indicator.states().last(),
        Some(&IndicatorState::idle(UiLanguage::Ru))
    );
}

// ---- the provider notice ----------------------------------------------------------------

fn has_notice(rig: &CallRig) -> bool {
    rig.indicator.states().iter().any(|s| {
        s.warnings
            .iter()
            .any(|w| w.kind == WarningKind::ProviderNotice)
    })
}

#[test]
fn provider_notice_once_per_new_non_loopback_host() {
    // Acceptance 8 (FR-031, I5): the first call on a new remote host shows
    // `providerNotice` (catalog text with the host) and remembers the host through the
    // settings port; the next call on that host shows nothing and remembers nothing; a
    // different host shows it again. Bite: the notice at every call, the host not
    // remembered (shown twice), remembered without being shown, the host text missing,
    // the host in a log line.
    let rig = CallRig::new();
    started(&rig, CallSource::Tray);
    let state = rig.indicator.states().last().cloned().expect("a state");
    let notice = state
        .warnings
        .iter()
        .find(|w| w.kind == WarningKind::ProviderNotice)
        .expect("the provider notice");
    assert_eq!(
        notice.text,
        "The other party's audio goes to provider api.example.com"
    );
    assert_eq!(rig.port.remembered(), vec!["api.example.com".to_string()]);
    rig.session.stop(StopReason::User);

    let second = CallRig::with(|s| s.calls.warned_hosts = vec!["api.example.com".to_string()]);
    started(&second, CallSource::Tray);
    assert!(
        !has_notice(&second),
        "a remembered host is not announced again"
    );
    assert!(second.port.remembered().is_empty());
    second.session.stop(StopReason::User);

    // The same rig, a second call on the same host after it was remembered.
    started(&rig, CallSource::Tray);
    let states = rig.indicator.states();
    let after_second_start = states.last().expect("a state");
    assert!(
        after_second_start
            .warnings
            .iter()
            .all(|w| w.kind != WarningKind::ProviderNotice),
        "{after_second_start:?}"
    );
    assert_eq!(rig.port.remembered().len(), 1);
    rig.session.stop(StopReason::User);

    rig.port
        .edit(|s| s.api.base_url = "https://api.other.example.org/v1".to_string());
    started(&rig, CallSource::Tray);
    let last = rig.indicator.states().last().cloned().expect("a state");
    let other = last
        .warnings
        .iter()
        .find(|w| w.kind == WarningKind::ProviderNotice)
        .expect("a new host is announced");
    assert!(
        other.text.ends_with("api.other.example.org"),
        "{}",
        other.text
    );
    assert_eq!(
        rig.port.remembered(),
        vec![
            "api.example.com".to_string(),
            "api.other.example.org".to_string()
        ]
    );
    rig.session.stop(StopReason::User);

    for raw in rig_log_lines(&rig) {
        assert!(!raw.contains("example"), "a host reached the log: {raw}");
    }
}

fn rig_log_lines(rig: &CallRig) -> Vec<String> {
    diag_support::all_lines(&rig.logs)
}

#[test]
fn a_loopback_host_gives_no_notice() {
    // Acceptance 8: localhost, 127.0.0.1 and ::1 are not providers: no notice, nothing
    // remembered. Bite: the loopback check missing.
    for url in [
        "http://localhost:8000/v1",
        "http://127.0.0.1:8000/v1",
        "http://[::1]:8000/v1",
    ] {
        let rig = CallRig::with(|s| s.api.base_url = url.to_string());
        started(&rig, CallSource::Tray);
        assert!(!has_notice(&rig), "{url}");
        assert!(rig.port.remembered().is_empty(), "{url}");
        rig.session.stop(StopReason::User);
    }
}

#[test]
fn a_host_that_could_not_be_remembered_is_announced_again() {
    // Acceptance 8, failure branch: the settings port fails the write exactly once
    // (F-024). The call still starts and the notice is shown, nothing is remembered; the
    // next call shows it again and this time remembers the host. Bite: the write error
    // refusing the start, the host counted as remembered after a failed write, the notice
    // withheld when the write failed.
    let rig = CallRig::new();
    rig.port.fail_next_remember();
    started(&rig, CallSource::Tray);
    assert!(has_notice(&rig));
    assert!(rig.port.remembered().is_empty());
    assert!(rig.session.is_recording());
    rig.session.stop(StopReason::User);

    started(&rig, CallSource::Tray);
    let state = rig.indicator.states().last().cloned().expect("a state");
    assert!(state
        .warnings
        .iter()
        .any(|w| w.kind == WarningKind::ProviderNotice));
    assert_eq!(rig.port.remembered(), vec!["api.example.com".to_string()]);
    rig.session.stop(StopReason::User);
}

// ---- T-307: the notice follows the role's engine -----------------------------------------

/// Every warning text of the last indicator state.
fn last_warning_texts(rig: &CallRig) -> Vec<String> {
    let state = rig.indicator.states().last().cloned().expect("a state");
    state.warnings.iter().map(|w| w.text.clone()).collect()
}

#[test]
fn the_notice_follows_the_final_engine_and_not_the_api_address() {
    // T-307 (T011, R8, #465, FR-031): with `calls.final_engine` `local_server` on a LAN
    // host, a record start announces and remembers that host and not the API host, as the
    // dictation engine is unset; the entry 1a writes for the host silences it; a loopback
    // local server gives no notice at all. Bite: the host read from `api.base_url` (1a's
    // rule), both hosts announced, the host not remembered, a host in a log line.
    let rig = CallRig::with(|s| {
        s.calls.final_engine = voicen_core::settings::CallEngine::LocalServer;
        s.local_server.base_url = "http://192.168.1.5:8000/v1".to_string();
    });
    started(&rig, CallSource::Tray);
    assert!(rig.session.is_recording());
    let texts = last_warning_texts(&rig);
    assert!(
        texts.iter().any(|t| t.ends_with("192.168.1.5")),
        "the LAN host is announced: {texts:?}"
    );
    assert!(
        texts.iter().all(|t| !t.contains("example.com")),
        "the API host is not announced: {texts:?}"
    );
    assert_eq!(rig.port.remembered(), vec!["192.168.1.5".to_string()]);
    rig.session.stop(StopReason::User);

    // The same host announced in 1a (the text `provider_host_of` writes): silent now.
    let known = CallRig::with(|s| {
        s.calls.final_engine = voicen_core::settings::CallEngine::LocalServer;
        s.local_server.base_url = "http://192.168.1.5:8000/v1".to_string();
        s.calls.warned_hosts = vec!["192.168.1.5".to_string()];
    });
    started(&known, CallSource::Tray);
    assert!(
        !has_notice(&known),
        "a remembered host is not announced again"
    );
    assert!(known.port.remembered().is_empty());
    known.session.stop(StopReason::User);

    // A local server on this computer is no provider, whatever the API address says.
    let local = CallRig::with(|s| {
        s.calls.final_engine = voicen_core::settings::CallEngine::LocalServer;
        s.local_server.base_url = "http://localhost:8000/v1".to_string();
    });
    started(&local, CallSource::Tray);
    assert!(!has_notice(&local), "a loopback host is no provider");
    assert!(local.port.remembered().is_empty());
    local.session.stop(StopReason::User);

    for rig in [&rig, &known, &local] {
        for raw in rig_log_lines(rig) {
            assert!(
                !raw.contains("example") && !raw.contains("192.168"),
                "a host reached the log: {raw}"
            );
        }
    }
}

#[test]
fn a_final_engine_host_that_could_not_be_remembered_is_announced_again() {
    // T-307, failure branch (contracts "Engines", FR-031): the settings port fails the
    // write exactly once (F-024). The call still starts and the final engine's host is
    // announced, nothing is remembered; the next call announces it again and remembers it.
    // Bite: the write error refusing the start, the notice withheld when the write
    // failed, the host counted as remembered after a failed write.
    let rig = CallRig::with(|s| {
        s.calls.final_engine = voicen_core::settings::CallEngine::LocalServer;
        s.local_server.base_url = "http://192.168.1.5:8000/v1".to_string();
    });
    rig.port.fail_next_remember();
    started(&rig, CallSource::Tray);
    let texts = last_warning_texts(&rig);
    assert!(
        texts.iter().any(|t| t.ends_with("192.168.1.5")),
        "announced although not remembered: {texts:?}"
    );
    assert!(rig.port.remembered().is_empty());
    assert!(rig.session.is_recording());
    rig.session.stop(StopReason::User);

    started(&rig, CallSource::Tray);
    assert!(has_notice(&rig), "announced again after the failed write");
    assert_eq!(rig.port.remembered(), vec!["192.168.1.5".to_string()]);
    rig.session.stop(StopReason::User);
}

// ---- #244: drops and gaps ---------------------------------------------------------------

fn meta_drops(rig: &CallRig) -> Vec<Value> {
    let folders = rig.folders();
    let Some(dir) = folders.first() else {
        return Vec::new();
    };
    let Ok(bytes) = std::fs::read(dir.join("meta.json")) else {
        return Vec::new();
    };
    let meta: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    meta["drops"].as_array().cloned().unwrap_or_default()
}

#[test]
fn dropped_blocks_are_logged_once_and_kept_in_meta() {
    // Decision #244 (I7): every Report::Dropped the writer receives gives exactly one
    // `call_track_dropped track= blocks= ms= at_ms=` WARN line and one meta.json
    // `drops[]` entry with the same values, written while the call runs and still there
    // (not duplicated) after stop. The writer is paused while the burst is fed, so the
    // channel (capacity 4) drops exactly the blocks past the fourth: 3 blocks of 20 ms,
    // then 2. Bite: no line, a line without the meta entry (or the reverse), the line
    // per block instead of per Report, a duplicate on stop, at_ms 0, track swapped,
    // the Gap logged as a drop.
    let rig = CallRig::with_capacity(4, |_| {});
    started(&rig, CallSource::Tray);

    let pause = rig.session.pause_writer();
    rig.source.feed(Track::Mic, 0, 140, 0.2);
    drop(pause);
    assert!(
        wait(|| meta_drops(&rig).len() == 1 && rig.lines_named("call_track_dropped").len() == 1),
        "the first drop reaches the log and the meta: {:?} / {:?}",
        meta_drops(&rig),
        rig.lines_named("call_track_dropped")
    );
    let pause = rig.session.pause_writer();
    rig.source.feed(Track::Mic, 140, 260, 0.2);
    drop(pause);
    assert!(
        wait(|| meta_drops(&rig).len() == 2 && rig.lines_named("call_track_dropped").len() == 2),
        "the second drop is a second line and a second entry"
    );
    rig.session.stop(StopReason::User);

    let lines = rig.lines_named("call_track_dropped");
    let drops = meta_drops(&rig);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(drops.len(), 2, "{drops:?}");
    for (line, expect_blocks, expect_ms) in [(&lines[0], 3, 60), (&lines[1], 2, 40)] {
        assert!(line.raw.contains(" WARN "), "{}", line.raw);
        assert_eq!(line.get("track"), Some("mic"));
        assert_eq!(line.get("blocks"), Some(expect_blocks.to_string().as_str()));
        assert_eq!(line.get("ms"), Some(expect_ms.to_string().as_str()));
    }
    let mut last_at = 0;
    for (line, entry, blocks, span) in
        [(&lines[0], &drops[0], 3, 60), (&lines[1], &drops[1], 2, 40)]
    {
        let at_ms: u64 = line.get("at_ms").expect("at_ms").parse().expect("a number");
        assert_eq!(entry["at_ms"], json!(at_ms), "the entry and the line agree");
        assert_eq!(entry["track"], json!("mic"));
        assert_eq!(entry["blocks"], json!(blocks));
        assert_eq!(entry["ms"], json!(span));
        assert_eq!(entry.as_object().expect("an object").len(), 4, "{entry}");
        assert!(
            at_ms > last_at || (last_at == 0 && std::ptr::eq(entry, &drops[0])),
            "drops are in order and the second is later than the first: {at_ms} after {last_at}"
        );
        assert!(at_ms <= 400, "at_ms is a position in the call: {at_ms}");
        last_at = at_ms;
    }
    let meta = rig.only_meta();
    assert_eq!(meta["state"], json!("ready-to-transcribe"));
    assert_eq!(
        meta["device_changes"],
        json!([]),
        "a drop is not a device change"
    );
    assert!(rig.lines_named("call_device").is_empty());
}

#[test]
fn a_system_drop_names_the_system_track() {
    // Decision #244 (I7), contract literal `call_track_dropped track=<mic|system>`: a
    // drop on the system track is logged and stored as `system`, and no mic entry
    // appears. Same mechanics as the mic test: the writer is held while the burst is fed,
    // so the channel (capacity 4) drops exactly the blocks past the fourth (3 of 20 ms).
    // Bite: `Writer::apply` passing `Track::Mic` (or any fixed track) to `self.dropped`.
    let rig = CallRig::with_capacity(4, |_| {});
    started(&rig, CallSource::Tray);

    let pause = rig.session.pause_writer();
    rig.source.feed(Track::System, 0, 140, 0.2);
    drop(pause);
    assert!(
        wait(|| meta_drops(&rig).len() == 1 && rig.lines_named("call_track_dropped").len() == 1),
        "the drop reaches the log and the meta: {:?} / {:?}",
        meta_drops(&rig),
        rig.lines_named("call_track_dropped")
    );
    rig.session.stop(StopReason::User);

    let lines = rig.lines_named("call_track_dropped");
    let drops = meta_drops(&rig);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0].get("track"), Some("system"), "{}", lines[0].raw);
    assert_eq!(lines[0].get("blocks"), Some("3"));
    assert_eq!(drops.len(), 1, "no entry for the mic: {drops:?}");
    assert_eq!(drops[0]["track"], json!("system"));
    assert_eq!(drops[0]["blocks"], json!(3));
    assert_eq!(drops[0]["ms"], json!(60));
}

#[test]
fn a_gap_without_a_device_change_leaves_no_line_and_no_entry() {
    // Decision #244: Report::Gap gives neither a call_track_dropped line nor a drops[]
    // entry (a gap tied to a device change is call_device, a later task). The mic stalls
    // for 500 ms between two blocks (a stamp jump, no channel drop). Bite: a Gap logged
    // or stored as a drop, a Gap recorded as a device change.
    // A capacity above the 65 blocks fed in one burst: no channel drop under load.
    let rig = CallRig::with_capacity(256, |_| {});
    started(&rig, CallSource::Tray);
    rig.source.feed(Track::System, 0, 1_300, 0.1);
    rig.source.feed(Track::Mic, 0, 400, 0.3);
    rig.source.feed(Track::Mic, 900, 1_300, 0.3);
    rig.session.stop(StopReason::User);
    assert!(rig.lines_named("call_track_dropped").is_empty());
    assert!(rig.lines_named("call_device").is_empty());
    let meta = rig.only_meta();
    assert_eq!(meta["drops"], json!([]));
    assert_eq!(meta["device_changes"], json!([]));
    assert_eq!(meta["state"], json!("ready-to-transcribe"));
}

#[test]
fn a_call_without_drops_has_an_empty_drops_list() {
    // Decision #244: `drops` is written as [] at create and stays [] after a clean stop.
    // Bite: the field absent or null at the start.
    let rig = CallRig::new();
    started(&rig, CallSource::Tray);
    assert_eq!(rig.only_meta()["drops"], json!([]));
    feed(&rig, 0, 400);
    rig.session.stop(StopReason::User);
    assert_eq!(rig.only_meta()["drops"], json!([]));
    assert!(rig.lines_named("call_track_dropped").is_empty());
}

/// Makes the next `meta.json` write of the only call folder fail: the file becomes a
/// directory, so the atomic rename onto it is refused (on every OS).
fn block_meta_writes(rig: &CallRig) {
    let folders = rig.folders();
    assert_eq!(folders.len(), 1, "premise: one call folder");
    std::fs::remove_file(folders[0].join("meta.json")).expect("remove meta.json");
    std::fs::create_dir(folders[0].join("meta.json")).expect("a directory named meta.json");
}

fn storage_failed_kinds(rig: &CallRig) -> Vec<String> {
    rig.lines_named("call_storage_failed")
        .iter()
        .map(|l| l.get("kind").unwrap_or("").to_string())
        .collect()
}

#[test]
fn a_failed_final_meta_write_is_logged_and_the_stop_still_completes() {
    // The stop writes meta.json last; when that write fails the session logs
    // `call_storage_failed kind=meta`, still logs `call_stopped`, turns the indicator off
    // and reports the stop (the failure is not swallowed and not fatal). Bite: the error
    // dropped at the `write_meta` call in `CallSession::finish` (no line), the stop
    // abandoned after it (no call_stopped, indicator left on).
    let rig = CallRig::new();
    started(&rig, CallSource::Tray);
    feed(&rig, 0, 200);
    block_meta_writes(&rig);
    assert!(rig.session.stop(StopReason::User));
    assert_eq!(storage_failed_kinds(&rig), vec!["meta".to_string()]);
    assert_eq!(rig.lines_named("call_stopped").len(), 1);
    assert_eq!(rig.indicator.recording_flags().last(), Some(&false));
}

#[test]
fn a_failed_meta_write_at_a_drop_is_logged_and_the_call_goes_on() {
    // #244: the drop's meta write fails once the file is blocked; the line for the drop
    // is still written, `call_storage_failed kind=meta` follows while the call runs, and
    // the call keeps recording. Bite: the write error dropped in `Writer::dropped`
    // (no call_storage_failed until the stop), the drop line skipped after the failure.
    let rig = CallRig::with_capacity(4, |_| {});
    started(&rig, CallSource::Tray);
    block_meta_writes(&rig);
    let pause = rig.session.pause_writer();
    rig.source.feed(Track::Mic, 0, 140, 0.2);
    drop(pause);
    assert!(
        wait(|| !storage_failed_kinds(&rig).is_empty()
            && rig.lines_named("call_track_dropped").len() == 1),
        "the drop line and the failed write reach the log while recording: {:?}",
        rig.call_lines()
    );
    assert_eq!(storage_failed_kinds(&rig)[0], "meta");
    assert!(rig.session.is_recording(), "the call goes on");
    assert!(rig.session.stop(StopReason::User));
}

// ---- the narrow settings writer ---------------------------------------------------------

struct Settings {
    file: Arc<FakeSettingsFile>,
    service: SettingsService,
}

fn real_service() -> Settings {
    let bytes = serde_json::to_vec(&defaults(OS)).expect("serialize");
    let file = Arc::new(FakeSettingsFile::with_bytes(&bytes));
    let (service, _) = SettingsService::load_or_init(
        SettingsDeps {
            file: file.clone(),
            credentials: Arc::new(FakeCredentialStore::new()),
            autostart: Arc::new(FakeAutostart::new()),
            hotkeys: Arc::new(FakeHotkeyRegistrar::new()),
            local_models: Arc::new(FakeDownloadedModels::new(&["base"])),
            clock: Arc::new(FakeClock::at(
                UNIX_EPOCH + Duration::from_secs(1_709_251_199),
            )),
            call_roots: Arc::new(FakeCallRoots::new()),
        },
        OS,
    );
    Settings { file, service }
}

fn host() -> voicen_core::settings::url::ProviderHost {
    let url = check_base_url("https://api.example.com/v1").expect("a valid url");
    provider_host(&url).expect("a remote host")
}

#[test]
fn remember_warned_host_writes_the_host_and_nothing_else() {
    // Acceptance 8 (I5, decision "narrow writer"): `SettingsService::remember_warned_host`
    // adds the host to `calls.warned_hosts`, writes the file once, publishes a new
    // snapshot, changes no other field, and is the `CallSettingsPort` of the real
    // service. Asking again for the same host writes nothing. Bite: a second writer path
    // that skips save_lock's file write (snapshot only, the host lost at restart), a
    // duplicate entry, another field touched, a write per call.
    let world = real_service();
    let before = world.service.snapshot();
    let writes_before = world.file.calls().len();
    let port: &dyn CallSettingsPort = &world.service;
    assert_eq!(port.remember_warned_host(&host()), Ok(()));
    let after = world.service.snapshot();
    assert_eq!(
        after.calls.warned_hosts,
        vec!["api.example.com".to_string()]
    );
    let mut expected = (*before).clone();
    expected.calls.warned_hosts = vec!["api.example.com".to_string()];
    assert_eq!(*after, expected, "only warned_hosts changed");
    assert_eq!(
        world.file.calls().len(),
        writes_before + 1,
        "one file write"
    );
    let stored: Value = serde_json::from_slice(&world.file.bytes().expect("a file")).expect("json");
    assert_eq!(stored["calls"]["warned_hosts"], json!(["api.example.com"]));
    assert_eq!(port.snapshot().calls.warned_hosts, after.calls.warned_hosts);

    assert_eq!(port.remember_warned_host(&host()), Ok(()));
    assert_eq!(
        world.file.calls().len(),
        writes_before + 1,
        "a known host writes nothing"
    );
    assert_eq!(world.service.snapshot().calls.warned_hosts.len(), 1);
}

#[test]
fn remember_warned_host_keeps_the_snapshot_when_the_write_fails() {
    // Acceptance 8, failure branch: the file write fails (once): the call returns
    // WarnedHostFailed, the snapshot in force is unchanged, the file is unchanged, and a
    // later call (the fake failed once) succeeds. Bite: the snapshot swapped before the
    // write, the error swallowed into Ok, the failure sticky.
    let world = real_service();
    let before = world.service.snapshot();
    let file_before = world.file.bytes();
    world.file.fail_write(io::ErrorKind::PermissionDenied);
    assert_eq!(
        world.service.remember_warned_host(&host()),
        Err(WarnedHostFailed)
    );
    assert_eq!(
        *world.service.snapshot(),
        *before,
        "the snapshot is unchanged"
    );
    assert_eq!(world.file.bytes(), file_before, "the file is unchanged");
    world.file.clear_failures();
    assert_eq!(world.service.remember_warned_host(&host()), Ok(()));
    assert_eq!(
        world.service.snapshot().calls.warned_hosts,
        vec!["api.example.com".to_string()]
    );
}

#[test]
fn remember_warned_host_writes_nothing_while_settings_are_unavailable() {
    // docs/decisions/settings.md "`Unavailable` (#19) writes nothing": with the settings
    // file unreadable at load, `remember_warned_host` returns WarnedHostFailed, the file
    // sees no write (only the load's read), and the snapshot in force is unchanged.
    // Bite: `SettingsService::remember_warned_host` without its `self.load.unavailable`
    // guard (the in-memory defaults written over the unreadable file).
    let file = Arc::new(FakeSettingsFile::new());
    file.fail_read(io::ErrorKind::PermissionDenied);
    let (service, outcome) = SettingsService::load_or_init(
        SettingsDeps {
            file: file.clone(),
            credentials: Arc::new(FakeCredentialStore::new()),
            autostart: Arc::new(FakeAutostart::new()),
            hotkeys: Arc::new(FakeHotkeyRegistrar::new()),
            local_models: Arc::new(FakeDownloadedModels::new(&["base"])),
            clock: Arc::new(FakeClock::at(
                UNIX_EPOCH + Duration::from_secs(1_709_251_199),
            )),
            call_roots: Arc::new(FakeCallRoots::new()),
        },
        OS,
    );
    assert!(
        matches!(outcome, voicen_core::settings::LoadOutcome::Unavailable(_)),
        "precondition: {outcome:?}"
    );
    let before = service.snapshot();
    let calls_before = file.calls();
    assert_eq!(service.remember_warned_host(&host()), Err(WarnedHostFailed));
    assert_eq!(file.calls(), calls_before, "no file call, no write");
    assert_eq!(file.bytes(), None, "the unreadable file is not replaced");
    assert_eq!(*service.snapshot(), *before, "the snapshot is unchanged");
}

#[test]
fn a_later_save_keeps_a_remembered_host() {
    // I5: the host written by the narrow writer survives an ordinary settings save (the
    // save keeps server-owned fields from the snapshot). Bite: the save resetting
    // warned_hosts to the draft's list.
    use voicen_core::secrets::KeyEdits;
    use voicen_core::settings::service::{SaveOutcome, SaveRequest};
    let world = real_service();
    assert_eq!(world.service.remember_warned_host(&host()), Ok(()));
    let mut draft = (*world.service.snapshot()).clone();
    draft.calls.warned_hosts = Vec::new();
    draft.auto_paste = !draft.auto_paste;
    let outcome = world.service.save(SaveRequest {
        settings: draft,
        keys: KeyEdits::default(),
        click_through: None,
    });
    assert!(matches!(outcome, SaveOutcome::Saved { .. }), "{outcome:?}");
    assert_eq!(
        world.service.snapshot().calls.warned_hosts,
        vec!["api.example.com".to_string()]
    );
}

#[test]
fn indicator_calls_are_the_closed_set() {
    // I4: the start publishes exactly the state and the recording flag, once each, in
    // that set of calls (no tick before any audio). Bite: a tick published at the start,
    // a second state for the same change.
    let rig = CallRig::new();
    started(&rig, CallSource::Tray);
    let calls = rig.indicator.calls();
    let kinds: Vec<&str> = calls
        .iter()
        .map(|c| match c {
            IndicatorCall::State(_) => "state",
            IndicatorCall::Tick(_) => "tick",
            IndicatorCall::Recording(_) => "recording",
        })
        .collect();
    assert_eq!(
        kinds.iter().filter(|k| **k == "state").count(),
        1,
        "{kinds:?}"
    );
    assert_eq!(
        kinds.iter().filter(|k| **k == "recording").count(),
        1,
        "{kinds:?}"
    );
    assert!(!kinds.contains(&"tick"), "{kinds:?}");
    rig.session.stop(StopReason::User);
}

// ---- T-149: device changes and silent-side warnings -------------------------------------
//
// Rules that bind these tests: F-018 (waits poll state: the device thread is observed
// through `FakeDevices::polls`, the writer through the subtitle consumer and the indicator
// ticks, never through a sleep), F-021 (the 2 s and 60 s rules run on the fake monotonic
// clock and on stamps; no wall-clock ceiling), F-024 (every error fake fails exactly one
// call, except `fail_all`, used only where the guarantee is about repeated failures: the
// retries every 2 s).

fn quiet(s: &mut CoreSettings) {
    s.calls.warned_hosts = vec!["api.example.com".to_string()];
}

fn quiet_with_mic(s: &mut CoreSettings) {
    quiet(s);
    s.microphone = Some(Microphone {
        id: "mic-1".to_string(),
        name: "Desk mic".to_string(),
    });
}

fn kind_count(rig: &CallRig, kind: WarningKind) -> usize {
    rig.indicator
        .states()
        .last()
        .map_or(0, |s| s.warnings.iter().filter(|w| w.kind == kind).count())
}

fn warning_ids(rig: &CallRig, kind: WarningKind) -> Vec<u32> {
    rig.indicator.states().last().map_or(Vec::new(), |s| {
        s.warnings
            .iter()
            .filter(|w| w.kind == kind)
            .map(|w| w.id)
            .collect()
    })
}

/// Every warning kind of the last published state except the provider notice.
fn warnings_but_provider(rig: &CallRig) -> Vec<WarningKind> {
    warnings_of(rig)
        .into_iter()
        .filter(|k| *k != WarningKind::ProviderNotice)
        .collect()
}

/// The device thread has gone round at least four more times.
fn polled(rig: &CallRig) {
    let before = rig.devices.polls();
    assert!(
        wait(|| rig.devices.polls() >= before + 4),
        "the device thread keeps polling"
    );
}

/// Moves the session's monotonic clock and waits until the device thread has read it.
fn advance(rig: &CallRig, d: Duration) {
    rig.mono.advance(d);
    polled(rig);
}

/// The consumer has all `upto_ms` of `tracks`, so the writer handled those blocks. Needs
/// subtitles on. Waits with the shared `BUDGET` as the stall budget (see `drained_within`).
fn drained(rig: &CallRig, tracks: &[Track], upto_ms: u64) {
    drained_within(rig, tracks, upto_ms, BUDGET);
}

/// `drained` with an explicit stall budget: waits until the consumer has all `upto_ms` of
/// `tracks`, and panics ("the writer stopped consuming") once the consumer's summed sample
/// counts have not grown for `budget`.
fn drained_within(rig: &CallRig, tracks: &[Track], upto_ms: u64, budget: Duration) {
    let want = fed(0, upto_ms);
    // T-239: a progress wait. The backlog (up to ~6 000 writer events for a 65 s burst)
    // may take longer than `budget` on a loaded host; the wait fails only when the
    // consumer's summed sample counts stop growing for `budget`, never on the total time.
    let count = || -> usize { tracks.iter().map(|t| rig.subtitles.samples(*t)).sum() };
    let ok = common::timing::eventually_progressing(budget, count, || {
        tracks.iter().all(|t| rig.subtitles.samples(*t) >= want)
    });
    let got: Vec<(Track, usize)> = tracks
        .iter()
        .map(|t| (*t, rig.subtitles.samples(*t)))
        .collect();
    assert!(
        ok,
        "the writer stopped consuming before {upto_ms} ms ({want} samples per track): no \
         progress for {budget:?}; consumed {got:?}"
    );
}

/// A tick made after the blocks fed here: ticks are made when a block is handled once
/// 100 ms of monotonic time passed, so the clock moves and each of `feeds` (track, amplitude)
/// gets one more 20 ms block at `at` ms (the next block of its stream). A tick proves only
/// that one block of one track was handled, so this proves the consumption of earlier
/// blocks only when the queues were empty before it: call it right after `drained()`.
fn barrier(rig: &CallRig, feeds: &[(Track, f32)], at: u64) -> IndicatorTick {
    let n = rig.indicator.ticks().len();
    rig.mono.advance(ms(150));
    for (track, amp) in feeds {
        rig.source.feed(*track, at, at + 20, *amp);
    }
    assert!(
        wait(|| rig.indicator.ticks().len() > n),
        "a tick follows the writer's round"
    );
    rig.indicator.ticks().last().cloned().expect("a tick")
}

fn meta_changes(rig: &CallRig) -> Vec<Value> {
    let folders = rig.folders();
    let Some(dir) = folders.first() else {
        return Vec::new();
    };
    let Ok(bytes) = std::fs::read(dir.join("meta.json")) else {
        return Vec::new();
    };
    let meta: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    meta["device_changes"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// A stored track decoded to samples in [-1, 1].
fn track_samples(rig: &CallRig, file: &str) -> Vec<f32> {
    let dir = rig.folders().first().cloned().expect("a call folder");
    let mut reader =
        OpusOggReader::open(File::open(dir.join(file)).expect(file)).expect("a readable track");
    let mut out = Vec::new();
    while let Some(window) = reader.next_window(1_000).expect("the track decodes") {
        out.extend(window.samples().iter().map(|s| f32::from(*s) / 32_768.0));
    }
    out
}

fn rms_between(samples: &[f32], from_ms: usize, to_ms: usize) -> f32 {
    let part = samples
        .get(from_ms * 16..to_ms * 16)
        .expect("the track reaches there");
    (part.iter().map(|x| x * x).sum::<f32>() / part.len() as f32).sqrt()
}

#[derive(Debug, Clone, Copy)]
enum Trigger {
    /// The shell reports the change (`DeviceEvents`).
    Event,
    /// The stream itself dies (`TrackSink::lost`).
    Loss,
}

fn device_lines(rig: &CallRig) -> Vec<voicen_core_support::Line> {
    rig.lines_named("call_device")
}

mod voicen_core_support {
    pub use crate::diag_support::Line;
}

#[test]
fn a_default_output_change_reopens_the_system_track_with_its_gap_in_meta_and_log() {
    // Acceptance 1 (T068/T069): a default-output change, whether the shell reports it or the
    // stream dies, reopens the system track on the new default (the old handle is stopped
    // before the new one opens, never two at once); the gap (<= 2 s) is silence in the stored
    // track and appears once in `call_device track=system cause=default_output_changed
    // gap_ms= to=<new id>` and once in meta.json `device_changes`, written while the call
    // runs; the mic is not touched, the call is not stopped, nothing is warned.
    // Bite: no reopen; the new open before the stop of the old one; gap_ms 0 or taken from
    // Report::Gap (silent under 200 ms); the line without the entry or the entry only at
    // stop; the entry's `to` the old id; a duplicate line for the revive's own Gap; a
    // reopen that stops the call; the mic reopened too.
    for trigger in [Trigger::Event, Trigger::Loss] {
        for gap in [120u64, 400, 1_900] {
            let tag = format!("{trigger:?}, gap {gap} ms");
            let rig = CallRig::with_capacity(1_024, quiet);
            started(&rig, CallSource::Tray);
            rig.source.feed_tone(Track::System, 0, 1_000, 0.2);
            rig.source.feed(Track::Mic, 0, 1_000, 0.3);
            rig.source.set_stamp_ms(1_000);
            match trigger {
                Trigger::Event => rig.devices.push(DeviceEvent::DefaultOutputChanged),
                Trigger::Loss => rig
                    .source
                    .lose(Track::System, LossCause::NotAvailable, 1_000),
            }
            assert!(
                wait(|| rig.source.ok_opens(Track::System) == 2),
                "{tag}: the system track is reopened"
            );
            let first = 1_000 + gap;
            rig.source.feed_tone(Track::System, first, first + 200, 0.2);
            assert!(
                wait(|| device_lines(&rig).len() == 1 && meta_changes(&rig).len() == 1),
                "{tag}: one line and one entry while the call runs: {:?} / {:?}",
                device_lines(&rig),
                meta_changes(&rig)
            );
            rig.source.feed(Track::Mic, 1_000, first + 200, 0.3);
            let end = first + 800;
            let mut t = first + 200;
            while t < end {
                rig.source.feed_tone(Track::System, t, t + 100, 0.2);
                rig.source.feed(Track::Mic, t, t + 100, 0.3);
                t += 100;
            }
            assert!(rig.session.is_recording(), "{tag}: the call goes on");
            rig.session.stop(StopReason::User);

            let trace = rig.source.trace();
            let stop_old = trace
                .iter()
                .position(|e| e == "stop system")
                .expect("stopped");
            let reopen = trace
                .iter()
                .enumerate()
                .filter(|(_, e)| *e == "open system")
                .map(|(i, _)| i)
                .nth(1)
                .expect("opened again");
            assert!(stop_old < reopen, "{tag}: stop before open: {trace:?}");
            assert_eq!(rig.source.peak_handles(Track::System), 1, "{tag}");
            assert_eq!(
                rig.source.ok_opens(Track::Mic),
                1,
                "{tag}: the mic is left alone"
            );
            assert_eq!(
                rig.source.opens()[2],
                (Track::System, TrackDevice::DefaultOutputLoopback),
                "{tag}"
            );

            let lines = device_lines(&rig);
            assert_eq!(lines.len(), 1, "{tag}: {lines:?}");
            let line = &lines[0];
            assert_eq!(line.get("track"), Some("system"), "{tag}");
            assert_eq!(line.get("cause"), Some("default_output_changed"), "{tag}");
            let new_id = reopened_id(Track::System, 2);
            assert_eq!(line.get("to"), Some(new_id.as_str()), "{tag}");
            assert!(!line.raw.contains(" WARN "), "{tag}: {}", line.raw);
            let gap_ms: u64 = line
                .get("gap_ms")
                .expect("gap_ms")
                .parse()
                .expect("a number");
            assert!(
                gap_ms + 25 >= gap && gap_ms <= gap + 25,
                "{tag}: gap_ms is the silence inserted: {gap_ms}"
            );

            let changes = meta_changes(&rig);
            assert_eq!(changes.len(), 1, "{tag}: {changes:?}");
            let entry = &changes[0];
            assert_eq!(entry["track"], json!("system"), "{tag}");
            assert_eq!(entry["cause"], json!("default_output_changed"), "{tag}");
            assert_eq!(entry["to"], json!(new_id), "{tag}");
            assert_eq!(
                entry["gap_ms"],
                json!(gap_ms),
                "{tag}: the line and the entry agree"
            );
            let at_ms = entry["at_ms"].as_u64().expect("at_ms");
            assert!(
                (950..=1_050).contains(&at_ms),
                "{tag}: where it happened: {at_ms}"
            );
            assert_eq!(
                entry.as_object().expect("object").len(),
                5,
                "{tag}: {entry}"
            );

            assert!(rig.lines_named("call_track_silent").is_empty(), "{tag}");
            assert!(rig.lines_named("call_track_dropped").is_empty(), "{tag}");
            assert!(warnings_but_provider(&rig).is_empty(), "{tag}: no warning");
            let meta = rig.only_meta();
            assert_eq!(meta["state"], json!("ready-to-transcribe"), "{tag}");
            let duration = meta["duration_ms"].as_u64().expect("a duration");
            assert!(
                duration + 200 >= end && duration <= end + 100,
                "{tag}: the call covers the gap: {duration} vs {end}"
            );

            let system = track_samples(&rig, "system.opus");
            assert!(rms_between(&system, 100, 900) > 0.03, "{tag}: audio before");
            if gap >= 400 {
                let gap_from = 1_150usize;
                let gap_to = usize::try_from(first).expect("fits") - 150;
                assert!(
                    rms_between(&system, gap_from, gap_to) < 0.005,
                    "{tag}: the gap is silence"
                );
            }
            let after = usize::try_from(first).expect("fits");
            assert!(
                rms_between(&system, after + 150, after + 700) > 0.03,
                "{tag}: audio after"
            );
        }
    }
}

#[test]
fn a_default_output_event_and_its_loss_reopen_once() {
    // Acceptance 1 / D1: one change, two signals. The reopen is running (the open is held
    // like a slow device) when the shell's event for the same change arrives; the new open
    // is already on the new default, so the event is absorbed: one reopen, one line, one
    // entry. Bite: a second reopen for the second signal (three opens, two lines), a trigger
    // queue that is not absorbed after the open, two handles at once.
    let rig = CallRig::with_capacity(1_024, quiet);
    started(&rig, CallSource::Tray);
    feed(&rig, 0, 1_000);
    rig.source.set_stamp_ms(1_000);
    rig.source.hold_opens();
    rig.source
        .lose(Track::System, LossCause::NotAvailable, 1_000);
    assert!(
        wait(|| rig.source.blocked_opens() == 1),
        "the reopen is running"
    );
    rig.devices.push(DeviceEvent::DefaultOutputChanged);
    rig.source.release_opens();
    assert!(wait(|| rig.source.ok_opens(Track::System) == 2));
    assert!(wait(|| rig.devices.pending() == 0), "the event was taken");
    rig.source.feed(Track::System, 1_200, 1_400, 0.1);
    assert!(wait(|| device_lines(&rig).len() == 1));
    polled(&rig);
    rig.source.feed(Track::System, 1_400, 1_800, 0.1);
    rig.source.feed(Track::Mic, 1_000, 1_800, 0.3);
    polled(&rig);
    rig.session.stop(StopReason::User);
    assert_eq!(rig.source.ok_opens(Track::System), 2, "one reopen");
    assert_eq!(rig.source.attempts(Track::System), 2, "one reopen attempt");
    assert_eq!(rig.source.peak_handles(Track::System), 1);
    assert_eq!(device_lines(&rig).len(), 1, "{:?}", device_lines(&rig));
    assert_eq!(meta_changes(&rig).len(), 1, "{:?}", meta_changes(&rig));
}

#[test]
fn a_lost_selected_mic_reopens_on_the_default_input_with_mic_changed_and_keeps_recording() {
    // Acceptance 2 (T068): the selected mic is removed (the shell says so, or its stream
    // dies): the mic track reopens on the default input, the indicator shows
    // `micChanged`, `call_device track=mic cause=mic_lost` and one `device_changes` entry
    // say so, the call is not stopped and the system track is not touched.
    // Bite: no reopen; a reopen on `Selected` again; no MicChanged warning; the call
    // stopped; the system track reopened; the cause `track_lost`.
    for trigger in [Trigger::Event, Trigger::Loss] {
        let tag = format!("{trigger:?}");
        let rig = CallRig::with_capacity(1_024, quiet_with_mic);
        started(&rig, CallSource::Tray);
        feed(&rig, 0, 1_000);
        rig.source.set_stamp_ms(1_000);
        match trigger {
            Trigger::Event => rig
                .devices
                .push(DeviceEvent::DeviceRemoved(DeviceId("mic-1".to_string()))),
            Trigger::Loss => rig.source.lose(Track::Mic, LossCause::NotAvailable, 1_000),
        }
        assert!(
            wait(|| rig.source.ok_opens(Track::Mic) == 2),
            "{tag}: the mic is reopened"
        );
        rig.source.feed(Track::Mic, 1_200, 1_400, 0.3);
        assert!(wait(|| device_lines(&rig).len() == 1), "{tag}");
        assert!(
            wait(|| kind_count(&rig, WarningKind::MicChanged) == 1),
            "{tag}: the notice is shown: {:?}",
            warnings_of(&rig)
        );
        rig.source.feed(Track::System, 1_000, 1_400, 0.1);
        assert!(rig.session.is_recording(), "{tag}: the call is not stopped");
        assert!(rig.lines_named("call_stopped").is_empty(), "{tag}");
        rig.session.stop(StopReason::User);

        assert_eq!(
            rig.source.opens(),
            vec![
                (Track::System, TrackDevice::DefaultOutputLoopback),
                (
                    Track::Mic,
                    TrackDevice::Selected(DeviceId("mic-1".to_string()))
                ),
                (Track::Mic, TrackDevice::DefaultInput),
            ],
            "{tag}"
        );
        let trace = rig.source.trace();
        let stop_old = trace.iter().position(|e| e == "stop mic").expect("stopped");
        let reopen = trace.iter().rposition(|e| e == "open mic").expect("opened");
        assert!(stop_old < reopen, "{tag}: stop before open: {trace:?}");
        let lines = device_lines(&rig);
        assert_eq!(lines.len(), 1, "{tag}: {lines:?}");
        assert_eq!(lines[0].get("track"), Some("mic"), "{tag}");
        assert_eq!(lines[0].get("cause"), Some("mic_lost"), "{tag}");
        let new_id = reopened_id(Track::Mic, 2);
        assert_eq!(lines[0].get("to"), Some(new_id.as_str()), "{tag}");
        let changes = meta_changes(&rig);
        assert_eq!(changes.len(), 1, "{tag}: {changes:?}");
        assert_eq!(changes[0]["track"], json!("mic"), "{tag}");
        assert_eq!(changes[0]["cause"], json!("mic_lost"), "{tag}");
        assert_eq!(changes[0]["to"], json!(new_id), "{tag}");
        assert_eq!(
            rig.only_meta()["state"],
            json!("ready-to-transcribe"),
            "{tag}"
        );
    }
}

#[test]
fn a_default_mic_follows_a_default_input_change() {
    // Acceptance 2 / FR-012 ("loss or change ... with a notice"): the mic is on "default"
    // (no saved microphone) and the default input changes: the mic reopens on the default
    // input, `call_device track=mic cause=mic_default_changed`, the notice shows, the call
    // goes on. Bite: the event ignored; the cause `mic_lost`; no notice.
    let rig = CallRig::with_capacity(1_024, quiet);
    started(&rig, CallSource::Tray);
    feed(&rig, 0, 1_000);
    rig.source.set_stamp_ms(1_000);
    rig.devices.push(DeviceEvent::DefaultInputChanged);
    assert!(wait(|| rig.source.ok_opens(Track::Mic) == 2));
    rig.source.feed(Track::Mic, 1_200, 1_400, 0.3);
    assert!(wait(|| device_lines(&rig).len() == 1));
    assert!(wait(|| kind_count(&rig, WarningKind::MicChanged) == 1));
    rig.session.stop(StopReason::User);
    assert_eq!(
        rig.source.opens().last(),
        Some(&(Track::Mic, TrackDevice::DefaultInput))
    );
    let lines = device_lines(&rig);
    assert_eq!(lines[0].get("track"), Some("mic"));
    assert_eq!(lines[0].get("cause"), Some("mic_default_changed"));
    assert_eq!(meta_changes(&rig)[0]["cause"], json!("mic_default_changed"));
    assert_eq!(rig.source.ok_opens(Track::System), 1);
}

#[test]
fn events_that_do_not_concern_the_open_devices_change_nothing() {
    // D1: a selected mic is explicit, so a default-input change does not touch it; the
    // removal of a device that is not in use does not either. Bite: every event reopening
    // something; the selected mic reopened on a default-input change.
    let rig = CallRig::with_capacity(1_024, quiet_with_mic);
    started(&rig, CallSource::Tray);
    feed(&rig, 0, 400);
    rig.devices.push(DeviceEvent::DefaultInputChanged);
    rig.devices.push(DeviceEvent::DeviceRemoved(DeviceId(
        "not-in-use".to_string(),
    )));
    assert!(wait(|| rig.devices.pending() == 0), "the events were taken");
    polled(&rig);
    advance(&rig, ms(2_500));
    assert_eq!(rig.source.attempts(Track::Mic), 1);
    assert_eq!(rig.source.attempts(Track::System), 1);
    assert!(device_lines(&rig).is_empty());
    assert!(meta_changes(&rig).is_empty());
    assert!(warnings_but_provider(&rig).is_empty());
    assert_eq!(rig.source.open_handles(), 2);
    rig.session.stop(StopReason::User);
}

#[test]
fn a_track_not_reopened_within_2_s_is_silent_warned_and_retried_every_2_s() {
    // Acceptance 3, failure branch (T068, FR-012, F-021): the system stream dies and every
    // open fails (Busy). Nothing is declared at 1.9 s; at 2 s: one `track_lost` warning
    // (published), one `call_track_silent track=system rule=lost` (WARN), one
    // `call_device cause=track_lost to=none` (WARN) with its entry; then one more open
    // attempt at 4 s and one at 6 s, none in between, and no second warning or line. When
    // the device is back the next attempt reopens it (`cause=reopened`, to=<new id>); the
    // warning stays until dismissed. The stored system track is zeros from the loss to the
    // new audio, and the call covers it. Bite: the declaration at 1 s or at 3 s; declared
    // without the warning, the line or the entry; the retries missing (opens stay at the
    // first attempt) or too fast; a warning per retry; the warning removed by the reopen;
    // the file short (no zeros while lost).
    let rig = CallRig::with_capacity(2_048, quiet);
    started(&rig, CallSource::Tray);
    rig.source.feed_tone(Track::System, 0, 1_000, 0.2);
    rig.source.feed(Track::Mic, 0, 1_000, 0.3);
    rig.source.set_stamp_ms(1_000);
    rig.source.fail_all(Track::System, OpenError::Busy);
    rig.source
        .lose(Track::System, LossCause::NotAvailable, 1_000);
    rig.source.feed(Track::Mic, 1_000, 9_000, 0.3);
    assert!(
        wait(|| rig.source.attempts(Track::System) >= 2),
        "the first attempt comes at once"
    );

    advance(&rig, ms(1_900));
    assert!(rig.lines_named("call_track_silent").is_empty());
    assert!(device_lines(&rig).is_empty());
    assert!(warnings_but_provider(&rig).is_empty());

    advance(&rig, ms(100));
    assert!(
        wait(|| {
            rig.lines_named("call_track_silent").len() == 1
                && device_lines(&rig).len() == 1
                && kind_count(&rig, WarningKind::TrackLost) == 1
                && meta_changes(&rig).len() == 1
        }),
        "silent at 2 s: {:?} / {:?} / {:?}",
        rig.lines_named("call_track_silent"),
        device_lines(&rig),
        warnings_of(&rig)
    );
    let silent = &rig.lines_named("call_track_silent")[0];
    assert_eq!(silent.get("track"), Some("system"));
    assert_eq!(silent.get("rule"), Some("lost"));
    assert!(silent.raw.contains(" WARN "), "{}", silent.raw);
    let changed = &device_lines(&rig)[0];
    assert_eq!(changed.get("track"), Some("system"));
    assert_eq!(changed.get("cause"), Some("track_lost"));
    assert_eq!(changed.get("to"), Some("none"));
    assert!(changed.raw.contains(" WARN "), "{}", changed.raw);
    let entry = &meta_changes(&rig)[0];
    assert_eq!(entry["track"], json!("system"));
    assert_eq!(entry["cause"], json!("track_lost"));
    assert_eq!(entry["to"], Value::Null);

    polled(&rig);
    let n = rig.source.attempts(Track::System);
    advance(&rig, ms(1_900));
    assert_eq!(rig.source.attempts(Track::System), n, "none before 4 s");
    advance(&rig, ms(100));
    assert!(
        wait(|| rig.source.attempts(Track::System) == n + 1),
        "one attempt at 4 s"
    );
    advance(&rig, ms(1_900));
    assert_eq!(rig.source.attempts(Track::System), n + 1, "none before 6 s");
    advance(&rig, ms(100));
    assert!(
        wait(|| rig.source.attempts(Track::System) == n + 2),
        "one attempt at 6 s"
    );
    polled(&rig);
    assert_eq!(rig.source.attempts(Track::System), n + 2);
    assert_eq!(rig.lines_named("call_track_silent").len(), 1, "once");
    assert_eq!(device_lines(&rig).len(), 1);
    assert_eq!(kind_count(&rig, WarningKind::TrackLost), 1);
    assert_eq!(rig.source.ok_opens(Track::System), 1);

    rig.source.heal(Track::System);
    advance(&rig, ms(2_000));
    assert!(
        wait(|| rig.source.ok_opens(Track::System) == 2),
        "the 8 s attempt reopens it"
    );
    rig.source.feed_tone(Track::System, 9_000, 9_200, 0.2);
    assert!(wait(
        || device_lines(&rig).len() == 2 && meta_changes(&rig).len() == 2
    ));
    rig.source.feed_tone(Track::System, 9_200, 9_800, 0.2);
    rig.source.feed(Track::Mic, 9_000, 9_800, 0.3);
    // The indicator goes idle at stop (it carries no warnings then): read the warning
    // while the call still runs.
    let lost_before_stop = kind_count(&rig, WarningKind::TrackLost);
    rig.session.stop(StopReason::User);

    let back = &device_lines(&rig)[1];
    assert_eq!(back.get("cause"), Some("reopened"));
    let new_id = reopened_id(Track::System, 2);
    assert_eq!(back.get("to"), Some(new_id.as_str()));
    let gap: u64 = back
        .get("gap_ms")
        .expect("gap_ms")
        .parse()
        .expect("a number");
    assert!((7_000..=9_000).contains(&gap), "the silence it cost: {gap}");
    assert_eq!(meta_changes(&rig)[1]["cause"], json!("reopened"));
    assert_eq!(lost_before_stop, 1, "the warning stays until dismissed");
    assert_eq!(rig.lines_named("call_track_silent").len(), 1);
    let duration = rig.only_meta()["duration_ms"].as_u64().expect("a duration");
    assert!(
        duration >= 9_600,
        "the call covers the lost stretch: {duration}"
    );
    let system = track_samples(&rig, "system.opus");
    assert!(rms_between(&system, 100, 900) > 0.03);
    assert!(
        rms_between(&system, 1_200, 8_800) < 0.005,
        "zeros from the loss on"
    );
    assert!(rms_between(&system, 9_150, 9_700) > 0.03);
}

#[test]
fn a_trigger_while_a_reopen_is_pending_is_absorbed() {
    // Invariant D1 (validation 1, V1): the system stream dies and every open fails (Busy),
    // so a reopen stays pending. A `DefaultOutputChanged` that comes 1 s after the loss and
    // another after the silent declaration are absorbed: no open of their own, the 2 s
    // deadline counts from the loss (silent exactly at loss + 2 s, not at event + 2 s), one
    // `call_track_silent`, one `to=none` line and entry, attempts only at the 2 s marks, and
    // the later success still says `cause=reopened` (not the event's cause). Bite: the guard
    // in `DeviceThread::trigger` removed (a fresh `Reopen` per event: an extra attempt at
    // once, the deadline restarted, a second declaration, the success with
    // `default_output_changed`).
    let rig = CallRig::with_capacity(2_048, quiet);
    started(&rig, CallSource::Tray);
    rig.source.feed(Track::System, 0, 1_000, 0.2);
    rig.source.feed(Track::Mic, 0, 1_000, 0.3);
    rig.source.set_stamp_ms(1_000);
    rig.source.fail_all(Track::System, OpenError::Busy);
    rig.source
        .lose(Track::System, LossCause::NotAvailable, 1_000);
    rig.source.feed(Track::Mic, 1_000, 9_000, 0.3);
    assert!(
        wait(|| rig.source.attempts(Track::System) >= 2),
        "the first attempt comes at once"
    );
    polled(&rig);
    let first = rig.source.attempts(Track::System);

    // 1 s into the pending reopen: the event is absorbed.
    advance(&rig, ms(1_000));
    rig.devices.push(DeviceEvent::DefaultOutputChanged);
    assert!(wait(|| rig.devices.pending() == 0), "the event was taken");
    polled(&rig);
    assert_eq!(
        rig.source.attempts(Track::System),
        first,
        "no open for an event while a reopen is pending"
    );
    advance(&rig, ms(900));
    assert!(rig.lines_named("call_track_silent").is_empty());
    assert!(device_lines(&rig).is_empty());

    // Loss + 2 s (event + 1 s): silent now, on the loss's deadline.
    advance(&rig, ms(100));
    assert!(
        wait(|| {
            rig.lines_named("call_track_silent").len() == 1
                && device_lines(&rig).len() == 1
                && meta_changes(&rig).len() == 1
        }),
        "silent at loss + 2 s: {:?} / {:?}",
        rig.lines_named("call_track_silent"),
        device_lines(&rig)
    );
    assert_eq!(device_lines(&rig)[0].get("to"), Some("none"));
    assert_eq!(device_lines(&rig)[0].get("cause"), Some("track_lost"));
    assert!(
        wait(|| rig.source.attempts(Track::System) == first + 1),
        "one attempt at the 2 s mark"
    );

    // After the declaration: the second event is absorbed too.
    rig.devices.push(DeviceEvent::DefaultOutputChanged);
    assert!(wait(|| rig.devices.pending() == 0), "the event was taken");
    polled(&rig);
    assert_eq!(
        rig.source.attempts(Track::System),
        first + 1,
        "no open for an event after the declaration"
    );
    advance(&rig, ms(1_900));
    assert_eq!(
        rig.source.attempts(Track::System),
        first + 1,
        "none before 4 s"
    );
    advance(&rig, ms(100));
    assert!(
        wait(|| rig.source.attempts(Track::System) == first + 2),
        "one attempt at 4 s"
    );
    advance(&rig, ms(1_900));
    assert_eq!(
        rig.source.attempts(Track::System),
        first + 2,
        "none before 6 s"
    );
    assert_eq!(
        rig.lines_named("call_track_silent").len(),
        1,
        "declared once"
    );
    assert_eq!(device_lines(&rig).len(), 1, "{:?}", device_lines(&rig));
    assert_eq!(meta_changes(&rig).len(), 1, "{:?}", meta_changes(&rig));

    // The 6 s attempt reopens it: the cause is the reopen, not the absorbed event.
    rig.source.heal(Track::System);
    advance(&rig, ms(100));
    assert!(
        wait(|| rig.source.ok_opens(Track::System) == 2),
        "the 6 s attempt reopens it"
    );
    assert_eq!(rig.source.attempts(Track::System), first + 3);
    rig.source.feed(Track::System, 7_000, 7_400, 0.2);
    assert!(
        wait(|| device_lines(&rig).len() == 2 && meta_changes(&rig).len() == 2),
        "{:?}",
        device_lines(&rig)
    );
    rig.session.stop(StopReason::User);
    let lines = device_lines(&rig);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[1].get("cause"), Some("reopened"));
    assert_eq!(
        lines.iter().filter(|l| l.get("to") == Some("none")).count(),
        1
    );
    let changes = meta_changes(&rig);
    assert_eq!(changes.len(), 2, "{changes:?}");
    assert_eq!(changes[1]["cause"], json!("reopened"));
    assert_eq!(
        changes.iter().filter(|c| c["to"] == Value::Null).count(),
        1,
        "{changes:?}"
    );
    assert_eq!(rig.lines_named("call_track_silent").len(), 1);
    assert_eq!(rig.source.ok_opens(Track::System), 2);
}

#[test]
fn no_device_left_gives_no_device() {
    // Acceptance 3, failure branch: the track is lost and the open says NoDevice (no output
    // or no input left): at 2 s the same silence, warning and `call_track_silent rule=lost`,
    // but the device line says `cause=no_device to=none`; each track names its own track
    // in the line and has its own warning text. Bite: `track_lost` instead of `no_device`;
    // the mic and the system track sharing one text; a track other than the lost one named.
    let mut texts = Vec::new();
    for track in [Track::System, Track::Mic] {
        let name = track.as_str();
        let rig = CallRig::with_capacity(1_024, quiet);
        started(&rig, CallSource::Tray);
        feed(&rig, 0, 1_000);
        rig.source.set_stamp_ms(1_000);
        rig.source.fail_all(track, OpenError::NoDevice);
        rig.source.lose(track, LossCause::NotAvailable, 1_000);
        assert!(wait(|| rig.source.attempts(track) >= 2), "{name}");
        advance(&rig, ms(2_000));
        assert!(
            wait(|| rig.lines_named("call_track_silent").len() == 1
                && device_lines(&rig).len() == 1
                && kind_count(&rig, WarningKind::TrackLost) == 1),
            "{name}: {:?} / {:?}",
            rig.lines_named("call_track_silent"),
            device_lines(&rig)
        );
        let silent = &rig.lines_named("call_track_silent")[0];
        assert_eq!(silent.get("track"), Some(name));
        assert_eq!(silent.get("rule"), Some("lost"));
        let changed = &device_lines(&rig)[0];
        assert_eq!(changed.get("track"), Some(name));
        assert_eq!(changed.get("cause"), Some("no_device"));
        assert_eq!(changed.get("to"), Some("none"));
        assert_eq!(meta_changes(&rig)[0]["cause"], json!("no_device"), "{name}");
        assert!(rig.session.is_recording(), "{name}: the call goes on");
        let state = rig.indicator.states().last().cloned().expect("a state");
        let warning = state
            .warnings
            .iter()
            .find(|w| w.kind == WarningKind::TrackLost)
            .expect("the warning");
        texts.push(warning.text.clone());
        rig.session.stop(StopReason::User);
    }
    assert_ne!(texts[0], texts[1], "one text per track: {texts:?}");
}

#[test]
fn a_track_without_packets_still_grows_with_the_other_track() {
    // D3 / R3 (#244: a paused loopback sends no packets): a track that delivers nothing is
    // advanced with zeros to the other track's stamps, so both files and `duration_ms`
    // cover the call and later times never shift. Bite: no advance (the silent track's file
    // and the duration stay at 0); the advance only for a lost track.
    for silent in [Track::System, Track::Mic] {
        let live = match silent {
            Track::System => Track::Mic,
            Track::Mic => Track::System,
        };
        let name = silent.as_str();
        let rig = CallRig::with_capacity(1_024, quiet);
        started(&rig, CallSource::Tray);
        rig.source.feed(live, 0, 3_000, 0.3);
        rig.session.stop(StopReason::User);
        let file = format!("{name}.opus");
        let dir = rig.folders()[0].clone();
        let scanned = scan(File::open(dir.join(&file)).expect("file")).expect("readable");
        assert_eq!(scanned.end, ReadEnd::Complete, "{name}");
        assert!(
            scanned.duration_48k >= 48 * 2_600,
            "{name}: grew with the other track: {}",
            scanned.duration_48k
        );
        let duration = rig.only_meta()["duration_ms"].as_u64().expect("a duration");
        assert!(duration >= 2_600, "{name}: {duration}");
        let samples = track_samples(&rig, &file);
        assert!(rms_between(&samples, 100, 2_500) < 0.002, "{name}: zeros");
    }
}

#[test]
fn the_communications_check_gives_the_warning_only_for_a_difference() {
    // Acceptance 4 (T068, FR-010): the check runs once per record start, before
    // `call_started`. Ok(true) is a difference: the `communications_device_differs`
    // warning is in the first published state and `call_started` says comms_differs=1.
    // Ok(false), Err(E_NOTFOUND) and any other Err are no difference (no warning, 0, no
    // extra line, the start succeeds). Bite: E_NOTFOUND (or every Err) as a difference;
    // an Err that refuses the start; the value not reaching the log; the check after the
    // start line; no check at all.
    let cases: [(Result<bool, i32>, bool, &str); 4] = [
        (Ok(true), true, "Ok(true)"),
        (Ok(false), false, "Ok(false)"),
        (Err(E_NOTFOUND), false, "Err(E_NOTFOUND)"),
        (Err(5), false, "Err(other)"),
    ];
    for (answer, differs, tag) in cases {
        let rig = CallRig::with(quiet);
        rig.comms.set(answer);
        started(&rig, CallSource::Tray);
        assert_eq!(rig.comms.calls(), 1, "{tag}: once per record start");
        let first = rig.indicator.states().first().cloned().expect("a state");
        let listed = first
            .warnings
            .iter()
            .filter(|w| w.kind == WarningKind::CommunicationsDevice)
            .count();
        assert_eq!(listed, usize::from(differs), "{tag}: {:?}", first.warnings);
        let lines = rig.lines_named("call_started");
        assert_eq!(lines.len(), 1, "{tag}");
        assert_eq!(
            lines[0].get("comms_differs"),
            Some(if differs { "1" } else { "0" }),
            "{tag}"
        );
        assert!(rig.lines_named("call_refused").is_empty(), "{tag}");
        rig.session.stop(StopReason::User);
        rig.session.toggle_record(true, CallSource::Tray);
        assert_eq!(rig.comms.calls(), 2, "{tag}: and again at the next start");
        rig.session.stop(StopReason::User);
    }
    // A subtitles start never asks; the record start on its captures asks once.
    let rig = CallRig::with(quiet);
    rig.comms.set(Ok(true));
    assert_eq!(
        rig.session.toggle_subtitles(true, CallSource::Switch),
        Toggled::Started
    );
    assert_eq!(rig.comms.calls(), 0, "subtitles only: no check");
    started(&rig, CallSource::Tray);
    assert_eq!(rig.comms.calls(), 1);
    rig.session.stop(StopReason::User);
}

/// FR-013 / R21 on one side: `silent` delivers audio of zeros while the other track speaks.
fn cant_hear_run(silent: Track) {
    let (kind, name) = match silent {
        Track::System => (WarningKind::CantHearOtherParty, "system"),
        Track::Mic => (WarningKind::CantHearYou, "mic"),
    };
    let speaking = match silent {
        Track::System => Track::Mic,
        Track::Mic => Track::System,
    };
    let rig = CallRig::with_capacity(16_384, quiet);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    started(&rig, CallSource::Tray);
    let both = [Track::Mic, Track::System];
    let flag = |tick: &IndicatorTick| match silent {
        Track::System => tick.system_silent,
        Track::Mic => tick.mic_silent,
    };
    let pos = std::cell::Cell::new(0u64);
    // Feeds `len` ms to both tracks (the silent one at `silent_amp`) and waits for the writer.
    let run = |len: u64, silent_amp: f32| {
        rig.source.feed(speaking, pos.get(), pos.get() + len, 0.3);
        rig.source
            .feed(silent, pos.get(), pos.get() + len, silent_amp);
        pos.set(pos.get() + len);
        drained(&rig, &both, pos.get());
    };
    // One more 20 ms of both tracks and the tick that follows it.
    let probe = |silent_amp: f32| {
        let tick = barrier(&rig, &[(speaking, 0.3), (silent, silent_amp)], pos.get());
        pos.set(pos.get() + 20);
        tick
    };

    run(59_000, 0.0);
    assert_eq!(
        kind_count(&rig, kind),
        0,
        "{name}: 59 s is not more than 60 s"
    );
    assert!(cant_hear_lines(&rig).is_empty(), "{name}");
    assert!(!flag(&probe(0.0)), "{name}: not silent yet");

    run(2_980, 0.0);
    assert!(
        wait(|| kind_count(&rig, kind) == 1 && cant_hear_lines(&rig).len() == 1),
        "{name}: after 60 s of silence: {:?} / {:?}",
        warnings_of(&rig),
        cant_hear_lines(&rig)
    );
    assert_eq!(cant_hear_lines(&rig)[0].get("track"), Some(name));
    assert!(cant_hear_lines(&rig)[0].raw.contains(" WARN "));
    assert!(flag(&probe(0.0)), "{name}: the tick says silent");

    run(63_000, 0.0);
    assert_eq!(kind_count(&rig, kind), 1, "{name}: once per stretch");
    assert_eq!(cant_hear_lines(&rig).len(), 1, "{name}: once per stretch");

    run(2_000, 0.3);
    assert!(!flag(&probe(0.3)), "{name}: speech clears the flag");
    assert_eq!(kind_count(&rig, kind), 1, "{name}: the warning stays");
    let id = warning_ids(&rig, kind)[0];
    assert!(rig.session.dismiss_warning(id), "{name}");
    assert_eq!(kind_count(&rig, kind), 0, "{name}");

    run(63_000, 0.0);
    assert!(
        wait(|| kind_count(&rig, kind) == 1 && cant_hear_lines(&rig).len() == 2),
        "{name}: a second stretch warns again: {:?} / {:?}",
        warnings_of(&rig),
        cant_hear_lines(&rig)
    );
    assert_ne!(warning_ids(&rig, kind)[0], id, "{name}: a new entry");
    rig.session.stop(StopReason::User);
}

#[test]
fn cant_hear_other_party_after_60_s_once_per_stretch_and_rearmed_by_speech() {
    // Acceptance 5 (T068, FR-013, R21): the mic has speech and the system track has none for
    // more than 60 s: one `cant_hear_other_party` warning, one `call_track_silent
    // rule=cant_hear track=system` line and the tick's `system_silent`; not at 59 s; not
    // again within the stretch; one speech second re-arms it (and clears the flag); a second
    // stretch gives a second line and, the first warning being dismissed, a new entry.
    // Bite: the threshold at 30 s or 90 s; a warning or line per second after 60 s; no
    // re-arm; `system_silent` always false; mic and system swapped.
    cant_hear_run(Track::System);
}

#[test]
fn cant_hear_you_after_60_s_of_mic_silence_mirrors_the_system_case() {
    // Acceptance 5, mirror case: the system track has speech and the mic none for more than
    // 60 s: `cant_hear_you`, `call_track_silent track=mic rule=cant_hear`, `mic_silent`.
    // Same bites as the system case, plus the kinds swapped.
    cant_hear_run(Track::Mic);
}

#[test]
fn no_cant_hear_when_nobody_speaks_or_the_silent_track_is_lost() {
    // Acceptance 5 boundaries (D4): 65 s of silence on both tracks gives no warning (the
    // other party did not speak either); a lost system track (zeros from the loss) gives
    // `track_lost` territory, never `cant_hear_other_party`. Bite: the rule firing on
    // silence alone; the rule not excluding a lost track.
    let rig = CallRig::with_capacity(8_192, quiet);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    started(&rig, CallSource::Tray);
    let both = [Track::Mic, Track::System];
    feed_silence_both(&rig);
    drained(&rig, &both, 65_000);
    barrier(&rig, &[(Track::Mic, 0.0), (Track::System, 0.0)], 65_000);
    assert!(hear_kinds(&rig).is_empty(), "{:?}", warnings_of(&rig));
    assert!(cant_hear_lines(&rig).is_empty());
    rig.session.stop(StopReason::User);

    let rig = CallRig::with_capacity(8_192, quiet);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    started(&rig, CallSource::Tray);
    feed(&rig, 0, 1_000);
    rig.source.set_stamp_ms(1_000);
    rig.source.fail_all(Track::System, OpenError::NoDevice);
    rig.source
        .lose(Track::System, LossCause::NotAvailable, 1_000);
    rig.source.feed(Track::Mic, 1_000, 65_000, 0.3);
    drained(&rig, &[Track::Mic], 65_000);
    assert!(hear_kinds(&rig).is_empty(), "{:?}", warnings_of(&rig));
    assert!(cant_hear_lines(&rig).is_empty());
    rig.session.stop(StopReason::User);
}

#[test]
fn a_lost_track_gives_no_cant_hear_once_its_zeros_are_placed() {
    // Acceptance 5 failure branch (D4), added by the developer: the lost system track is
    // filled with zeros up to the mic's last block (D3) - checked after the stop, when the
    // zeros are surely placed (the duration covers them) - and those zeros never count as
    // a silent stretch. Bite: lost-track time counted as silence.
    let rig = CallRig::with_capacity(8_192, quiet);
    started(&rig, CallSource::Tray);
    feed(&rig, 0, 1_000);
    rig.source.set_stamp_ms(1_000);
    rig.source.fail_all(Track::System, OpenError::NoDevice);
    rig.source
        .lose(Track::System, LossCause::NotAvailable, 1_000);
    rig.source.feed(Track::Mic, 1_000, 65_000, 0.3);
    rig.session.stop(StopReason::User);
    let duration = rig.only_meta()["duration_ms"].as_u64().expect("a duration");
    assert!(duration >= 64_000, "the lost track was filled: {duration}");
    assert!(
        cant_hear_lines(&rig).is_empty(),
        "{:?}",
        cant_hear_lines(&rig)
    );
}

fn feed_silence_both(rig: &CallRig) {
    rig.source.feed_both(0, 65_000, 0.0, 0.0);
}

fn hear_kinds(rig: &CallRig) -> Vec<WarningKind> {
    warnings_of(rig)
        .into_iter()
        .filter(|k| {
            matches!(
                k,
                WarningKind::CantHearOtherParty | WarningKind::CantHearYou
            )
        })
        .collect()
}

fn cant_hear_lines(rig: &CallRig) -> Vec<voicen_core_support::Line> {
    rig.lines_named("call_track_silent")
        .into_iter()
        .filter(|l| l.get("rule") == Some("cant_hear"))
        .collect()
}

fn mic_default_change(rig: &CallRig, n: usize, from: u64) {
    rig.devices.push(DeviceEvent::DefaultInputChanged);
    assert!(
        wait(|| rig.source.ok_opens(Track::Mic) == n + 1),
        "change {n}: the mic is reopened"
    );
    rig.source.feed(Track::Mic, from, from + 200, 0.3);
    assert!(wait(|| device_lines(rig).len() == n), "change {n}: logged");
}

#[test]
fn a_dismissed_warning_comes_back_on_its_next_trigger_and_a_listed_one_is_not_duplicated() {
    // Acceptance 6 (T068, FR-006, D4): a warning stays in the list until dismissed. A second
    // trigger of a kind that is still listed adds no second entry (but is still a device
    // change: line and entry). `dismiss_warning(id)` removes that entry, republishes the
    // indicator state inside the session lock and answers true; an unknown or already
    // removed id, or a session that does not record, answers false. The next trigger of the
    // dismissed kind adds a new entry with a new id. Bite: a duplicate entry per trigger; a
    // dismiss that removes nothing, removes by kind, or does not republish; a dismiss of an
    // unknown id answering true; a dismissed kind that never comes back.
    let rig = CallRig::with_capacity(1_024, quiet);
    assert!(!rig.session.dismiss_warning(1), "no call records");
    started(&rig, CallSource::Tray);
    feed(&rig, 0, 400);

    mic_default_change(&rig, 1, 400);
    assert!(wait(|| kind_count(&rig, WarningKind::MicChanged) == 1));
    let first = warning_ids(&rig, WarningKind::MicChanged);

    mic_default_change(&rig, 2, 800);
    barrier(&rig, &[(Track::Mic, 0.3)], 1_000);
    assert_eq!(
        warning_ids(&rig, WarningKind::MicChanged),
        first,
        "a listed kind is not added again"
    );
    assert_eq!(meta_changes(&rig).len(), 2, "every change is an entry");

    assert!(rig.session.dismiss_warning(first[0]));
    assert_eq!(kind_count(&rig, WarningKind::MicChanged), 0);
    assert_eq!(
        rig.indicator.held_flags().last(),
        Some(&true),
        "republished inside the lock"
    );
    assert!(!rig.session.dismiss_warning(first[0]), "already gone");
    assert!(!rig.session.dismiss_warning(first[0] + 1_000), "unknown");

    mic_default_change(&rig, 3, 1_200);
    assert!(wait(|| kind_count(&rig, WarningKind::MicChanged) == 1));
    let again = warning_ids(&rig, WarningKind::MicChanged);
    assert_ne!(again, first, "a new entry with a new id");
    rig.session.stop(StopReason::User);
    assert!(!rig.session.dismiss_warning(again[0]), "the call is over");
}

#[test]
fn subtitles_only_reopens_a_lost_track_silently() {
    // D6: with subtitles on and record off, a lost track is still reopened (the captions
    // go on), but nothing reaches the log, the calls root, the indicator or the shell.
    // Bite: the reopen skipped while record is off; a `call_device` line or a meta entry
    // without a call; an indicator state or notice.
    let rig = CallRig::with_capacity(256, quiet);
    assert_eq!(
        rig.session.toggle_subtitles(true, CallSource::Switch),
        Toggled::Started
    );
    rig.source.feed_both(0, 400, 0.3, 0.1);
    assert!(consumer_has(&rig, fed(0, 400)));
    rig.source.set_stamp_ms(400);
    rig.source.lose(Track::System, LossCause::NotAvailable, 400);
    assert!(
        wait(|| rig.source.ok_opens(Track::System) == 2),
        "the track is reopened"
    );
    rig.source.feed(Track::System, 500, 700, 0.1);
    assert!(wait(
        || rig.subtitles.samples(Track::System) >= fed(0, 400) + fed(500, 700)
    ));
    let trace = rig.source.trace();
    let stop_old = trace
        .iter()
        .position(|e| e == "stop system")
        .expect("stopped");
    let reopen = trace
        .iter()
        .rposition(|e| e == "open system")
        .expect("opened");
    assert!(stop_old < reopen, "{trace:?}");
    assert!(rig.call_lines().is_empty(), "{:?}", rig.call_lines());
    assert!(rig.root_files().is_empty(), "{:?}", rig.root_files());
    assert!(rig.indicator.calls().is_empty());
    assert!(rig.shell.calls().is_empty());
    rig.session.toggle_subtitles(false, CallSource::Switch);
}

// ---- T-222: a track down under subtitles stays down when record is turned on ------------

/// Subtitles run, both tracks delivered 1 s, then the system stream dies at 1 s and every
/// open fails with `NoDevice`: the device thread's reopen is pending (I8). The source clock
/// stands at 1 s, which is where a record start will place the call's position 0.
fn subtitles_with_a_lost_system_track() -> CallRig {
    let rig = CallRig::with_capacity(16_384, quiet);
    assert_eq!(
        rig.session.toggle_subtitles(true, CallSource::Switch),
        Toggled::Started
    );
    rig.source.feed_both(0, 1_000, 0.3, 0.1);
    assert!(
        consumer_has(&rig, fed(0, 1_000)),
        "premise: both tracks flow"
    );
    rig.source.set_stamp_ms(1_000);
    rig.source.fail_all(Track::System, OpenError::NoDevice);
    rig.source
        .lose(Track::System, LossCause::NotAvailable, 1_000);
    assert!(
        wait(|| rig.source.attempts(Track::System) >= 2),
        "premise: the first reopen attempt comes at once"
    );
    rig
}

fn lines_with(rig: &CallRig, head: &str) -> Vec<usize> {
    rig.call_lines()
        .iter()
        .enumerate()
        .filter(|(_, l)| l.head == head)
        .map(|(i, _)| i)
        .collect()
}

#[test]
fn record_on_after_a_track_declared_silent_under_subtitles_marks_the_call_lost() {
    // T-222 Acceptance 1 and the failure branch (I10, I8): subtitles on, the system stream
    // dies and every open fails (`NoDevice`); the device thread declares it silent at 2 s
    // while record is off (D6: nothing logged, stored or shown, and never sent again). Then
    // record is turned on and the mic speaks for more than 60 s. The new call is marked
    // lost as if the loss had happened at its start: exactly one `TrackLost{system}`
    // warning, one `call_track_silent rule=lost` line and one `call_device cause=no_device
    // to=none` line plus one meta entry at position 0, all after `call_started`; and no
    // `cant_hear_*` warning or line for the dead track.
    // Bite: the Silent outcome still dropped with record off (no warning, line or entry);
    // the lost timeline not seeded (the dead track padded as a live one, `cant_hear` fires);
    // the declaration raised twice (a second warning entry, line or meta entry); the
    // declaration emitted before `call_started`; the entry not at position 0.
    let rig = subtitles_with_a_lost_system_track();
    advance(&rig, ms(2_000));
    polled(&rig);
    assert!(
        rig.call_lines().is_empty(),
        "premise (D6): the declaration under subtitles is silent: {:?}",
        rig.call_lines()
    );
    started(&rig, CallSource::Tray);
    rig.source.feed(Track::Mic, 1_000, 64_000, 0.3);
    drained(&rig, &[Track::Mic], 64_000);
    let lost_listed = wait(|| kind_count(&rig, WarningKind::TrackLost) == 1);
    let warnings = warnings_but_provider(&rig);
    rig.session.stop(StopReason::User);

    let lines = rig.call_lines();
    let started_at = lines_with(&rig, "call_started");
    assert_eq!(started_at.len(), 1, "{lines:?}");
    let silent = lines_with(&rig, "call_track_silent");
    let silent_lost: Vec<_> = silent
        .iter()
        .filter(|i| lines[**i].get("rule") == Some("lost"))
        .collect();
    assert_eq!(
        silent_lost.len(),
        1,
        "one call_track_silent rule=lost for the new call: {lines:?}"
    );
    assert_eq!(lines[*silent_lost[0]].get("track"), Some("system"));
    assert!(*silent_lost[0] > started_at[0], "after call_started");
    let device = lines_with(&rig, "call_device");
    assert_eq!(device.len(), 1, "one call_device line: {lines:?}");
    let line = &lines[device[0]];
    assert_eq!(line.get("track"), Some("system"));
    assert_eq!(line.get("cause"), Some("no_device"));
    assert_eq!(line.get("to"), Some("none"));
    assert!(device[0] > started_at[0], "after call_started");

    let changes = meta_changes(&rig);
    assert_eq!(changes.len(), 1, "one entry: {changes:?}");
    assert_eq!(changes[0]["track"], json!("system"));
    assert_eq!(changes[0]["cause"], json!("no_device"));
    assert_eq!(changes[0]["to"], Value::Null);
    assert_eq!(
        changes[0]["at_ms"],
        json!(0),
        "lost from the call's start: {changes:?}"
    );

    assert!(lost_listed, "one TrackLost warning is listed: {warnings:?}");
    assert_eq!(
        warnings
            .iter()
            .filter(|k| **k == WarningKind::TrackLost)
            .count(),
        1,
        "once: {warnings:?}"
    );
    assert!(
        !warnings.iter().any(|k| matches!(
            k,
            WarningKind::CantHearOtherParty | WarningKind::CantHearYou
        )),
        "a track with no device is never 'cannot hear': {warnings:?}"
    );
    assert!(
        cant_hear_lines(&rig).is_empty(),
        "{:?}",
        cant_hear_lines(&rig)
    );
}

#[test]
fn record_on_while_a_reopen_is_pending_declares_the_loss_from_call_start() {
    // T-222 Acceptance 1, the other sub-case (I10): the system stream died under subtitles
    // and the reopen is pending, not yet declared (1 s of 2 s); record is turned on; the
    // mic speaks 2 s (the dead track follows it with zeros), then the 2 s mark passes and
    // the device thread declares it. The declaration is for the whole call: its entry is at
    // position 0 (not where the zeros stand), one TrackLost, no `cant_hear` for that track
    // after more than 60 s of mic speech.
    // Bite: the timeline not marked lost at attach (the entry at where the zeros stand, and
    // `cant_hear` fires); the declaration made twice; the declaration dropped.
    let rig = subtitles_with_a_lost_system_track();
    advance(&rig, ms(500));
    assert!(rig.call_lines().is_empty(), "premise: nothing declared yet");
    started(&rig, CallSource::Tray);
    // The dead track is stalled for the writer once the monotonic clock moved on (500 ms),
    // so it follows the mic's 2 s with zeros before the 2 s mark declares it.
    advance(&rig, ms(500));
    rig.source.feed(Track::Mic, 1_000, 3_000, 0.3);
    drained(&rig, &[Track::Mic], 3_000);
    advance(&rig, ms(1_000));
    assert!(
        wait(|| rig.lines_named("call_track_silent").len() == 1),
        "the declaration at 2 s is logged for this call: {:?}",
        rig.call_lines()
    );
    assert!(wait(|| meta_changes(&rig).len() == 1), "and stored");
    let entry = &meta_changes(&rig)[0];
    assert_eq!(entry["track"], json!("system"));
    assert_eq!(entry["to"], Value::Null);
    assert_eq!(
        entry["at_ms"],
        json!(0),
        "declared from the call's start: {entry}"
    );

    rig.source.feed(Track::Mic, 3_000, 64_000, 0.3);
    drained(&rig, &[Track::Mic], 64_000);
    let lost_listed = wait(|| kind_count(&rig, WarningKind::TrackLost) == 1);
    let warnings = warnings_but_provider(&rig);
    rig.session.stop(StopReason::User);

    assert!(lost_listed, "one TrackLost warning: {warnings:?}");
    assert_eq!(
        warnings
            .iter()
            .filter(|k| **k == WarningKind::TrackLost)
            .count(),
        1,
        "{warnings:?}"
    );
    assert!(
        !warnings.iter().any(|k| matches!(
            k,
            WarningKind::CantHearOtherParty | WarningKind::CantHearYou
        )),
        "{warnings:?}"
    );
    assert!(
        cant_hear_lines(&rig).is_empty(),
        "{:?}",
        cant_hear_lines(&rig)
    );
    assert_eq!(rig.lines_named("call_track_silent").len(), 1, "once");
    assert_eq!(device_lines(&rig).len(), 1, "once");
    assert_eq!(meta_changes(&rig).len(), 1, "once");
}

#[test]
fn reopen_after_record_on_over_a_lost_track_records_the_gap_from_call_start() {
    // T-222 Acceptance 2 (decisions #344 Q1 (a), I9): the track was down when record
    // started (declared silent under subtitles). When it reopens at 4 s, its device change
    // records the whole silence of this call, from position 0 to where the new audio lands
    // (new audio is stamped 5 s, the call started at 1 s: about 4 000 ms), not gap 0; the
    // call also holds the earlier to=none entry, so two entries and two lines.
    // Bite: the gap kept at 0 for a record started after the loss; the gap measured from
    // the attach or from the reopen instead of position 0; the reopen entry missing.
    let rig = subtitles_with_a_lost_system_track();
    advance(&rig, ms(2_000));
    polled(&rig);
    started(&rig, CallSource::Tray);
    rig.source.feed(Track::Mic, 1_000, 5_000, 0.3);
    drained(&rig, &[Track::Mic], 5_000);
    rig.source.heal(Track::System);
    advance(&rig, ms(2_000));
    assert!(
        wait(|| rig.source.ok_opens(Track::System) == 2),
        "the 4 s attempt reopens it"
    );
    rig.source.feed_tone(Track::System, 5_000, 5_200, 0.2);
    rig.source.feed(Track::Mic, 5_000, 6_000, 0.3);
    rig.source.feed_tone(Track::System, 5_200, 6_000, 0.2);
    let reopen_stored = wait(|| {
        meta_changes(&rig)
            .iter()
            .any(|c| c["cause"] == json!("reopened"))
    });
    rig.session.stop(StopReason::User);

    assert!(
        reopen_stored,
        "the reopen is stored: {:?} / {:?}",
        device_lines(&rig),
        meta_changes(&rig)
    );
    assert_eq!(
        device_lines(&rig).len(),
        2,
        "the declaration and the reopen, each once: {:?}",
        device_lines(&rig)
    );
    assert_eq!(meta_changes(&rig).len(), 2, "{:?}", meta_changes(&rig));
    let changes = meta_changes(&rig);
    let back = changes
        .iter()
        .find(|c| c["cause"] == json!("reopened"))
        .unwrap_or_else(|| panic!("a reopened entry: {changes:?}"));
    let new_id = reopened_id(Track::System, 2);
    assert_eq!(back["to"], json!(new_id));
    assert_eq!(back["at_ms"], json!(0), "from position 0: {back}");
    let gap = back["gap_ms"].as_u64().expect("gap_ms");
    assert!(
        (3_750..=4_250).contains(&gap),
        "the whole silence of this call, 0 to where the audio lands: {gap}"
    );
    let line = device_lines(&rig)
        .into_iter()
        .find(|l| l.get("cause") == Some("reopened"))
        .expect("a reopened line");
    assert_eq!(line.get("gap_ms"), Some(gap.to_string().as_str()));
    assert_eq!(line.get("to"), Some(new_id.as_str()));
}

/// Holds the writer parked right after a record start, while the queued declaration of a
/// track down at the start has had no round, and lets it go from another thread after
/// `after`, so a `stop` (which waits for the writer) can run meanwhile. Best effort: if the
/// writer's round got in first the declaration is already made and the tests below still
/// pass; they bite when the pause wins, which it does unless the host stalls the thread
/// for more than the writer's 2 ms idle.
fn release_later(pause: WriterPause, after: Duration) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        std::thread::sleep(after);
        drop(pause);
    })
}

#[test]
fn record_on_then_a_stop_before_the_writers_next_round_still_declares_the_track_that_was_down() {
    // T-222 AC-1 / AC-3 (failure branch, stop side): the declaration queued at attach is
    // made by the writer's next round after `call_started`; a stop that reaches the writer
    // first makes it in `end_recording`, so the call still has its `to=none` line, entry
    // at 0 and `call_track_silent rule=lost`, each once.
    // Bite: `Writer::end_recording` not making the queued declaration.
    let rig = subtitles_with_a_lost_system_track();
    advance(&rig, ms(2_000));
    polled(&rig);
    started(&rig, CallSource::Tray);
    let pause = rig.session.pause_writer();
    let release = release_later(pause, Duration::from_millis(150));
    rig.session.stop(StopReason::User);
    release.join().expect("release thread");

    let lines = rig.call_lines();
    let started_at = lines_with(&rig, "call_started");
    assert_eq!(started_at.len(), 1, "{lines:?}");
    let device = lines_with(&rig, "call_device");
    assert_eq!(device.len(), 1, "one call_device line: {lines:?}");
    assert_eq!(lines[device[0]].get("to"), Some("none"));
    assert!(device[0] > started_at[0], "after call_started");
    let silent = lines_with(&rig, "call_track_silent");
    assert_eq!(silent.len(), 1, "once: {lines:?}");
    assert_eq!(lines[silent[0]].get("rule"), Some("lost"));
    let changes = meta_changes(&rig);
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0]["to"], Value::Null);
    assert_eq!(changes[0]["at_ms"], json!(0));
}

#[test]
fn record_on_then_a_reopen_before_the_writers_next_round_follows_the_declaration() {
    // T-222 AC-2 (line order): record on over a declared-silent track, the writer held; the
    // track reopens and its audio is queued meanwhile. When the writer runs it handles the
    // reopen before it has made the call's declaration: the declaration still comes first
    // (`to=none` line, entry at 0), then the reopen with its gap from position 0.
    // Bite: `Writer::settle` settling a track whose declaration is still queued (the
    // reopen line before the `to=none` one, and the declaration's entry no longer at 0).
    let rig = subtitles_with_a_lost_system_track();
    advance(&rig, ms(2_000));
    polled(&rig);
    started(&rig, CallSource::Tray);
    let pause = rig.session.pause_writer();
    rig.source.heal(Track::System);
    advance(&rig, ms(2_000));
    assert!(
        wait(|| rig.source.ok_opens(Track::System) == 2),
        "the 4 s attempt reopens it"
    );
    rig.source.feed(Track::Mic, 1_000, 5_000, 0.3);
    rig.source.feed_tone(Track::System, 5_000, 5_200, 0.2);
    rig.source.feed(Track::Mic, 5_000, 6_000, 0.3);
    rig.source.feed_tone(Track::System, 5_200, 6_000, 0.2);
    let release = release_later(pause, Duration::from_millis(150));
    rig.session.stop(StopReason::User);
    release.join().expect("release thread");

    let lines = rig.call_lines();
    let device = lines_with(&rig, "call_device");
    assert_eq!(device.len(), 2, "{lines:?}");
    assert_eq!(lines[device[0]].get("to"), Some("none"), "first: {lines:?}");
    assert_eq!(lines[device[1]].get("cause"), Some("reopened"));
    let changes = meta_changes(&rig);
    assert_eq!(changes.len(), 2, "{changes:?}");
    assert_eq!(changes[0]["to"], Value::Null);
    assert_eq!(changes[0]["at_ms"], json!(0), "{changes:?}");
    assert_eq!(changes[1]["cause"], json!("reopened"));
    assert_eq!(changes[1]["at_ms"], json!(0), "{changes:?}");
}

#[test]
fn a_reopen_before_the_declaration_replay_leaves_the_next_call_live() {
    reopen_before_the_replay_then_the_next_call(false);
}

#[test]
fn a_reopen_before_the_writers_round_replay_leaves_the_next_call_live() {
    reopen_before_the_replay_then_the_next_call(true);
}

/// `round_replay`: the held writer is let go and makes the replay in its own round
/// (`flush_warnings`) before the record off; else the record off comes first and the
/// replay is `end_recording`'s.
fn reopen_before_the_replay_then_the_next_call(round_replay: bool) {
    // T-222 review r1 #1 (I9/I10): record on over a declared-silent track, the writer held;
    // the track reopens and its audio is queued meanwhile, so the writer handles the reopen
    // before it replays the call's queued declaration. The replay must only make the
    // call-side declaration: the device state of the (now live) track stays live. Record
    // off with subtitles kept, the system track fed, record on again: the second call has
    // no `call_device` line, no `call_track_silent` line, no meta entry and no new
    // `TrackLost` warning for the system track.
    // Bite: the replay (`flush_warnings` / `end_recording` through `outcome`) rewriting the
    // writer's device state of a live track (down, silent) so the next attach seeds it lost.
    // Best effort like the two tests above: it bites when `pause_writer` wins the race.
    let rig = subtitles_with_a_lost_system_track();
    advance(&rig, ms(2_000));
    polled(&rig);
    started(&rig, CallSource::Tray);
    let pause = rig.session.pause_writer();
    rig.source.heal(Track::System);
    advance(&rig, ms(2_000));
    assert!(
        wait(|| rig.source.ok_opens(Track::System) == 2),
        "the 4 s attempt reopens it"
    );
    rig.source.feed(Track::Mic, 1_000, 5_000, 0.3);
    rig.source.feed_tone(Track::System, 5_000, 5_200, 0.2);
    rig.source.feed(Track::Mic, 5_000, 6_000, 0.3);
    rig.source.feed_tone(Track::System, 5_200, 6_000, 0.2);
    // The record off reaches the writer while it is held, so the writer handles the reopen
    // and then makes the queued declaration in `end_recording`, under the session's lock.
    if round_replay {
        // Bite: `Writer::flush_warnings` making the replay through `outcome`.
        drop(pause);
        assert!(
            wait(|| !device_lines(&rig).is_empty()),
            "the round made the declaration: {:?}",
            rig.call_lines()
        );
        assert_eq!(
            rig.session.toggle_record(false, CallSource::Tray),
            Toggled::Stopped
        );
    } else {
        let release = release_later(pause, Duration::from_millis(150));
        assert_eq!(
            rig.session.toggle_record(false, CallSource::Tray),
            Toggled::Stopped
        );
        release.join().expect("release thread");
    }
    assert_eq!(
        device_lines(&rig).len(),
        2,
        "premise: the first call has its declaration and its reopen: {:?}",
        rig.call_lines()
    );
    assert!(rig.session.is_subtitles(), "record off keeps subtitles");
    let lines_before = rig.call_lines().len();
    let lost_before = warning_ids(&rig, WarningKind::TrackLost);

    rig.source.set_stamp_ms(6_000);
    started(&rig, CallSource::Tray);
    rig.source.feed(Track::Mic, 6_000, 8_000, 0.3);
    rig.source.feed_tone(Track::System, 6_000, 8_000, 0.2);
    drained(&rig, &[Track::Mic], 8_000);
    let _ = barrier(&rig, &[(Track::Mic, 0.3), (Track::System, 0.2)], 8_000);
    rig.session.stop(StopReason::User);

    let lines = rig.call_lines();
    let second = &lines[lines_before..];
    assert!(
        second.iter().any(|l| l.head == "call_started"),
        "premise: the second call started: {second:?}"
    );
    assert!(
        !second.iter().any(|l| l.head == "call_device"),
        "a live track has no device line in the second call: {second:?}"
    );
    assert!(
        !second.iter().any(|l| l.head == "call_track_silent"),
        "a live track is not declared silent in the second call: {second:?}"
    );
    let folders = rig.folders();
    assert_eq!(folders.len(), 2, "two call folders: {folders:?}");
    let meta: Value =
        serde_json::from_slice(&std::fs::read(folders[1].join("meta.json")).expect("meta.json"))
            .expect("meta.json is JSON");
    assert!(
        meta["device_changes"]
            .as_array()
            .is_none_or(|changes| changes.is_empty()),
        "no device entry in the second call: {meta}"
    );
    let lost_after = warning_ids(&rig, WarningKind::TrackLost);
    assert!(
        lost_after.iter().all(|id| lost_before.contains(id)),
        "no new TrackLost warning: before {lost_before:?}, after {lost_after:?}"
    );
}

#[test]
fn closing_while_a_reopen_is_pending_leaves_no_handle_open() {
    // D1: a stop that comes while a reopen is running (the open is held like a slow
    // device) waits for it, stops the handle it produced and joins the device thread: no
    // handle stays open, every success was stopped once, the event stream is dropped, the
    // call is finished. Bite: the device thread not joined or not stopped at close (a
    // leaked handle); a handle opened after the stop kept; the stream not dropped.
    let rig = CallRig::with_capacity(256, quiet);
    started(&rig, CallSource::Tray);
    feed(&rig, 0, 400);
    rig.source.set_stamp_ms(400);
    assert_eq!(rig.devices.opened(), 1);
    rig.source.hold_opens();
    rig.source.lose(Track::System, LossCause::NotAvailable, 400);
    assert!(
        wait(|| rig.source.blocked_opens() == 1),
        "the reopen is running"
    );
    let session = rig.session.clone();
    let stopper = std::thread::spawn(move || session.stop(StopReason::Exit));
    assert!(
        wait(|| rig.session.try_is_recording().is_none()),
        "stop holds the session lock while it closes"
    );
    rig.source.release_opens();
    assert!(
        stopper.join().expect("stop returns"),
        "a call was recording"
    );
    assert_eq!(rig.source.open_handles(), 0, "{:?}", rig.source.trace());
    assert_eq!(
        rig.source.stops(),
        rig.source.ok_opens(Track::System) + rig.source.ok_opens(Track::Mic),
        "every handle that opened was stopped once"
    );
    assert_eq!(rig.source.peak_handles(Track::System), 1);
    assert_eq!(rig.devices.alive(), 0, "the event stream is dropped");
    assert_eq!(rig.only_meta()["state"], json!("ready-to-transcribe"));
    assert_eq!(rig.lines_named("call_stopped").len(), 1);
}

// ---- T-144: storage failure, low disk, the 4 h limit ------------------------------------

fn track_scan(rig: &CallRig, file: &str) -> voicen_core::call::codec::TrackScan {
    scan(File::open(rig.folders()[0].join(file)).expect(file)).expect("a readable track")
}

fn track_sizes(rig: &CallRig) -> [u64; 2] {
    ["mic.opus", "system.opus"].map(|f| std::fs::metadata(rig.folders()[0].join(f)).expect(f).len())
}

fn call_meta_bytes(rig: &CallRig) -> Vec<u8> {
    std::fs::read(rig.folders()[0].join("meta.json")).expect("meta.json")
}

/// Ticks once per mono second for `secs` seconds.
fn tick_secs(rig: &CallRig, secs: u64) {
    for _ in 0..secs {
        rig.mono.advance(ms(1_000));
        rig.session.tick();
    }
}

#[test]
fn a_write_failure_stops_the_call_keeps_flushed_audio_and_leaves_meta_recording() {
    // Acceptance 4 (failure branch): the mic file's write fails once (F-024: one call).
    // The writer stops writing BOTH tracks (the sizes stay), no mid-call meta write
    // follows (a device change after the failure included), `tick` stops the call:
    // `meta.json` stays `recording` byte for byte, `call_storage_failed kind=write` and
    // `call_stopped reason=storage_error` are logged, the only notice is
    // `Stopped{StorageError}` (never `CallSavedTranscribing`), the indicator is off and the
    // flushed audio reads back. Bite: the stop swallowed (still recording after tick), the
    // other track still written, `finish` writing ready-to-transcribe, a mid-call
    // write_meta after the failure, the saved notice, the failure not logged.
    let rig = CallRig::with_capacity(8_192, quiet);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    started(&rig, CallSource::Tray);
    let both = [Track::Mic, Track::System];
    // 4 s before the fault: the timeline and resampler hold a little back, so a bit under
    // 4 s reaches each encoder, which is at least two full 1 s Ogg pages on disk (a
    // 2 s feed put only one there: 47 688 granule, and the next write was the fault).
    rig.source.feed_both(0, 4_000, 0.3, 0.2);
    rig.source.set_stamp_ms(4_000);
    rig.mono.advance(ms(4_000));
    drained(&rig, &both, 4_000);
    let meta_before = call_meta_bytes(&rig);
    // What the tracks hold before the fault: the stop must keep at least this.
    let synced = ["mic.opus", "system.opus"].map(|file| track_scan(&rig, file).duration_48k);
    for (file, kept) in ["mic.opus", "system.opus"].iter().zip(synced) {
        assert!(kept >= 2 * 48_000 - 312, "{file}: two pages synced, {kept}");
    }

    rig.opener.fail_next_write("mic.opus");
    rig.source.feed_both(4_000, 6_000, 0.3, 0.2);
    rig.source.set_stamp_ms(6_000);
    rig.mono.advance(ms(2_000));
    drained(&rig, &both, 6_000);
    assert!(
        wait(|| !rig.lines_named("call_storage_failed").is_empty()),
        "the write failure is logged"
    );
    let failed = rig.lines_named("call_storage_failed");
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!(failed[0].get("kind"), Some("write"));

    rig.source.feed_both(6_000, 7_000, 0.3, 0.2);
    rig.source.set_stamp_ms(7_000);
    drained(&rig, &both, 7_000);
    let baseline = track_sizes(&rig);
    // A device change after the failure: the mic reopens and `call_device` is logged, which
    // is where the session would write `device_changes` into meta.json mid-call.
    rig.devices.push(DeviceEvent::DefaultInputChanged);
    assert!(wait(|| rig.source.ok_opens(Track::Mic) == 2));
    rig.source.feed(Track::Mic, 7_400, 7_800, 0.3);
    rig.source.feed(Track::System, 7_000, 9_000, 0.2);
    rig.source.set_stamp_ms(9_000);
    rig.mono.advance(ms(2_000));
    drained(&rig, &[Track::System], 9_000);
    assert!(
        wait(|| device_lines(&rig).len() == 1),
        "the change was handled"
    );
    assert_eq!(call_meta_bytes(&rig), meta_before, "no mid-call meta write");

    rig.session.tick();
    assert!(!rig.session.is_recording(), "the tick stopped the call");
    assert_eq!(track_sizes(&rig), baseline, "no byte after the failure");
    for (file, kept) in ["mic.opus", "system.opus"].iter().zip(synced) {
        let scanned = track_scan(&rig, file);
        assert_eq!(scanned.end, ReadEnd::Truncated, "{file}");
        assert!(
            scanned.duration_48k >= kept,
            "{file}: flushed audio kept, {} < {kept}",
            scanned.duration_48k
        );
    }
    assert_eq!(call_meta_bytes(&rig), meta_before, "meta.json untouched");
    let meta = rig.only_meta();
    assert_eq!(meta["state"], json!("recording"));
    assert!(rig
        .root_files()
        .iter()
        .all(|p| !p.to_string_lossy().ends_with(".tmp")));
    let stopped = rig.lines_named("call_stopped");
    assert_eq!(stopped.len(), 1);
    assert_eq!(stopped[0].get("reason"), Some("storage_error"));
    assert_eq!(
        rig.shell.calls(),
        vec![ShellCall::Notice(CallNotice::Stopped {
            reason: StopReason::StorageError
        })]
    );
    assert_eq!(rig.indicator.recording_flags().last(), Some(&false));
    // US4 #5, I-b: the stopped call is no longer the store's active call, so its
    // `recording` meta lists as Recovered in the same run (bite: `finish` not releasing).
    let listed = rig.store.list(&call_support::settings(&rig.root).calls);
    let states: Vec<ListState> = listed.entries.iter().map(|e| e.state).collect();
    assert_eq!(states, vec![ListState::Recovered]);
}

#[test]
fn after_a_write_failure_a_drop_is_not_written_into_meta() {
    // Acceptance 4 (failure branch), I-d: after the first failed track write the writer
    // makes no mid-call `write_meta`, a drop included: the drop is still logged
    // (`call_track_dropped`), but meta.json stays byte-equal to the one of the start until
    // the stop, which leaves it `recording`. The mic's first audio page write fails once
    // (F-024). Fed in 80 ms steps the channel (capacity 4) drops nothing until the writer
    // is held for the burst, which drops exactly the blocks past the fourth. Bite: the
    // `rec.failed` return in the writer's drop handling removed.
    let rig = CallRig::with_capacity(4, |_| {});
    rig.session.toggle_subtitles(true, CallSource::Switch);
    started(&rig, CallSource::Tray);
    let meta_before = call_meta_bytes(&rig);
    rig.opener.fail_next_write("mic.opus");
    let mut at = 0;
    while rig.lines_named("call_storage_failed").is_empty() {
        assert!(at < 4_000, "the mic's first page write fails");
        rig.source.feed(Track::Mic, at, at + 80, 0.3);
        at += 80;
        drained(&rig, &[Track::Mic], at);
    }
    assert!(rig.lines_named("call_track_dropped").is_empty());

    let pause = rig.session.pause_writer();
    rig.source.feed(Track::Mic, at, at + 140, 0.3);
    drop(pause);
    assert!(
        wait(|| rig.lines_named("call_track_dropped").len() == 1),
        "the drop after the failure is handled"
    );
    assert_eq!(call_meta_bytes(&rig), meta_before, "no mid-call meta write");

    rig.session.tick();
    assert!(!rig.session.is_recording(), "the tick stopped the call");
    assert_eq!(call_meta_bytes(&rig), meta_before, "meta.json untouched");
    assert_eq!(rig.only_meta()["state"], json!("recording"));
}

/// What any stop after a failed track write leaves (Acceptance 4, FR-016, I-d; review
/// round 1 #1): whatever reason was asked, the stop is a storage-error stop. meta.json is
/// byte-equal to `meta_before` (still `recording`, no duration that counts audio never
/// written), `call_stopped reason=storage_error`, the only notice `Stopped{StorageError}`
/// (never `CallSavedTranscribing`), the indicator off, and the call lists as Recovered.
#[track_caller]
fn stopped_as_storage_error(rig: &CallRig, meta_before: &[u8]) {
    assert!(!rig.session.is_recording(), "the stop ended the call");
    // Compared as text so a rewrite reads in the failure (state, duration, stop reason).
    assert_eq!(
        String::from_utf8_lossy(&call_meta_bytes(rig)),
        String::from_utf8_lossy(meta_before),
        "meta.json untouched after a write failure"
    );
    assert_eq!(rig.only_meta()["state"], json!("recording"));
    let stopped = rig.lines_named("call_stopped");
    assert_eq!(stopped.len(), 1, "{stopped:?}");
    assert_eq!(stopped[0].get("reason"), Some("storage_error"));
    assert_eq!(
        rig.shell.calls(),
        vec![ShellCall::Notice(CallNotice::Stopped {
            reason: StopReason::StorageError
        })]
    );
    assert_eq!(rig.indicator.recording_flags().last(), Some(&false));
    let listed = rig.store.list(&call_support::settings(&rig.root).calls);
    let states: Vec<ListState> = listed.entries.iter().map(|e| e.state).collect();
    assert_eq!(states, vec![ListState::Recovered]);
}

#[test]
fn a_user_stop_after_a_write_failure_is_a_storage_error_stop() {
    // Review round 1 #1 (second path): the writer's failure only raises a flag that `tick`
    // acts on later; a user stop in that window (no tick at all here) must still stop as
    // `storage_error` from the writer's own fact, not rewrite meta.json ready-to-transcribe.
    // Subtitles on: the stop goes through the writer's Detach. The mic's write fails once
    // (F-024); progress is read from the log line and the consumer, never from ticks
    // (F-031). Bite: `finish` deciding keep_meta / the logged reason from the asked
    // reason only, `stop` noticing from the asked reason.
    let rig = CallRig::with_capacity(8_192, quiet);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    started(&rig, CallSource::Tray);
    let both = [Track::Mic, Track::System];
    rig.source.feed_both(0, 4_000, 0.3, 0.2);
    rig.source.set_stamp_ms(4_000);
    rig.mono.advance(ms(4_000));
    drained(&rig, &both, 4_000);
    let meta_before = call_meta_bytes(&rig);

    rig.opener.fail_next_write("mic.opus");
    rig.source.feed_both(4_000, 6_000, 0.3, 0.2);
    rig.source.set_stamp_ms(6_000);
    drained(&rig, &both, 6_000);
    assert!(
        wait(|| !rig.lines_named("call_storage_failed").is_empty()),
        "the write failure is logged"
    );
    let baseline = track_sizes(&rig);

    assert_eq!(
        rig.session.toggle_record(false, CallSource::Tray),
        Toggled::Stopped
    );
    stopped_as_storage_error(&rig, &meta_before);
    assert_eq!(track_sizes(&rig), baseline, "no byte after the failure");
    assert!(rig.session.is_subtitles(), "subtitles go on");
}

#[test]
fn an_exit_stop_after_a_write_failure_is_a_storage_error_stop() {
    // Review round 1 #1 (second path): the quit-time `stop(Exit)` in the window between
    // the writer's failure and the next tick (no tick here). Subtitles off: the stop goes
    // through the captures' close. The mic's write fails once (F-024); the failure is
    // observed on the log line only (F-031). Bite: as above, through the close path.
    let rig = CallRig::with_capacity(8_192, quiet);
    started(&rig, CallSource::Tray);
    let meta_before = call_meta_bytes(&rig);
    rig.opener.fail_next_write("mic.opus");
    rig.source.feed_both(0, 4_000, 0.3, 0.2);
    rig.source.set_stamp_ms(4_000);
    rig.mono.advance(ms(4_000));
    assert!(
        wait(|| !rig.lines_named("call_storage_failed").is_empty()),
        "the write failure is logged"
    );

    assert!(rig.session.stop(StopReason::Exit));
    stopped_as_storage_error(&rig, &meta_before);
}

#[test]
fn free_space_is_polled_every_10_s_warns_once_below_1_gb_and_stops_below_200_mb() {
    // Acceptance 5: the call folder's free space is polled every 10 s of mono time (the
    // first poll within 10 s of the start); below 1 GB exactly one `low_disk` warning
    // (not repeated at later polls, not back after a dismissal); below 200 MB the call
    // stops with saving (`call_storage_failed kind=low_disk`, `call_stopped
    // reason=low_disk`, ready-to-transcribe, readable tracks, notice Stopped{LowDisk}).
    // A failing poll is skipped silently. Bite: a poll every 5 s or 20 s, the wrong
    // threshold, the warning repeated, the stop without a log line, the meta left
    // `recording`, the poll error stopping the call.
    let rig = CallRig::with(quiet);
    started(&rig, CallSource::Tray);
    let start = rig.mono.read();
    feed(&rig, 0, 2_000);
    tick_secs(&rig, 35);
    let polls = rig.disk.poll_times();
    assert!(polls.len() >= 3, "{polls:?}");
    assert!(
        polls[0] <= start + ms(10_000),
        "the first poll is due by 10 s"
    );
    for pair in polls.windows(2) {
        assert_eq!(pair[1] - pair[0], ms(10_000), "one poll every 10 s");
    }
    for dir in rig.disk.polled_dirs() {
        assert_eq!(dir, rig.folders()[0], "the call folder is asked");
    }
    assert!(warnings_but_provider(&rig).is_empty());

    rig.disk.set_error(io::ErrorKind::PermissionDenied);
    tick_secs(&rig, 25);
    assert!(rig.session.is_recording(), "a failed poll is skipped");
    assert!(rig.lines_named("call_storage_failed").is_empty());
    assert!(warnings_but_provider(&rig).is_empty());

    rig.disk.set_free(900 * call_support::MB);
    tick_secs(&rig, 25);
    assert!(rig.session.is_recording());
    assert_eq!(warnings_but_provider(&rig), vec![WarningKind::LowDisk]);
    let id = rig.indicator.states().last().expect("state").warnings[0].id;
    tick_secs(&rig, 30);
    let low = rig
        .indicator
        .states()
        .iter()
        .flat_map(|s| s.warnings.iter())
        .filter(|w| w.kind == WarningKind::LowDisk)
        .map(|w| w.id)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(low.len(), 1, "one warning id over the whole call: {low:?}");
    assert!(rig.session.dismiss_warning(id));
    tick_secs(&rig, 30);
    assert!(
        warnings_but_provider(&rig).is_empty(),
        "not listed again after a dismissal"
    );
    assert!(rig.session.is_recording());

    rig.disk.set_free(100 * call_support::MB);
    tick_secs(&rig, 10);
    assert!(!rig.session.is_recording(), "below 200 MB the call stops");
    let failed = rig.lines_named("call_storage_failed");
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!(failed[0].get("kind"), Some("low_disk"));
    let stopped = rig.lines_named("call_stopped");
    assert_eq!(stopped.len(), 1);
    assert_eq!(stopped[0].get("reason"), Some("low_disk"));
    let meta = rig.only_meta();
    assert_eq!(meta["state"], json!("ready-to-transcribe"));
    assert_eq!(meta["stop_reason"], json!("low_disk"));
    for file in ["mic.opus", "system.opus"] {
        let scanned = track_scan(&rig, file);
        assert_eq!(scanned.end, ReadEnd::Complete, "{file}");
    }
    assert!(rig
        .shell
        .calls()
        .contains(&ShellCall::Notice(CallNotice::Stopped {
            reason: StopReason::LowDisk
        })));
    assert_eq!(rig.session.next_deadline(), None, "off: no deadline");
}

#[test]
fn between_200_mb_and_1_gb_the_call_keeps_recording() {
    // Acceptance 5 boundary: 200 MB exactly is not "below 200 MB". Bite: `<=`.
    let rig = CallRig::with(quiet);
    started(&rig, CallSource::Tray);
    rig.disk.set_free(200 * call_support::MB);
    tick_secs(&rig, 40);
    assert!(rig.session.is_recording());
    assert_eq!(warnings_but_provider(&rig), vec![WarningKind::LowDisk]);
    rig.session.stop(StopReason::User);
}

#[test]
fn a_poll_just_under_200_mb_stops_the_call_with_low_disk() {
    // Acceptance 5 boundary (validation round 1, mutant 44): one byte under 200 MB is
    // "below 200 MB", so the call stops with saving. Bite: a lower stop threshold
    // (150 MB, 199 MB) that the 100 MB poll of the main test lets through.
    let rig = CallRig::with(quiet);
    started(&rig, CallSource::Tray);
    feed(&rig, 0, 2_000);
    rig.disk.set_free(200 * call_support::MB - 1);
    tick_secs(&rig, 10);
    assert!(!rig.session.is_recording(), "one byte under 200 MB stops");
    let failed = rig.lines_named("call_storage_failed");
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!(failed[0].get("kind"), Some("low_disk"));
    let stopped = rig.lines_named("call_stopped");
    assert_eq!(stopped.len(), 1, "{stopped:?}");
    assert_eq!(stopped[0].get("reason"), Some("low_disk"));
    assert_eq!(rig.only_meta()["stop_reason"], json!("low_disk"));
}

#[test]
fn a_poll_just_under_1_gb_warns_and_exactly_1_gb_does_not() {
    // Acceptance 5 boundary: exactly 1 GB is not "below 1 GB" (no warning over three
    // polls); one byte under it gives the one `low_disk` warning and the call keeps
    // recording. Bite: a lower warn threshold (950 MB, the 900 MB poll of the main test
    // lets it through), `<=` instead of `<`.
    let rig = CallRig::with(quiet);
    started(&rig, CallSource::Tray);
    rig.disk.set_free(call_support::GB);
    tick_secs(&rig, 30);
    assert!(!rig.disk.poll_times().is_empty(), "the disk was polled");
    assert!(rig.session.is_recording());
    assert!(
        warnings_but_provider(&rig).is_empty(),
        "exactly 1 GB is not below 1 GB"
    );
    rig.disk.set_free(call_support::GB - 1);
    tick_secs(&rig, 10);
    assert!(rig.session.is_recording(), "a warning, not a stop");
    assert_eq!(warnings_but_provider(&rig), vec![WarningKind::LowDisk]);
    assert!(rig.lines_named("call_storage_failed").is_empty());
    rig.session.stop(StopReason::User);
}

#[test]
fn four_hours_stop_with_max_length() {
    // Acceptance 6: at 4 h of mono time since the start the call stops with
    // `max_length`, saved as ready-to-transcribe, notice Stopped{MaxLength}; one second
    // before it still records. Bite: 3 h or 5 h, no stop, the reason `user`.
    let rig = CallRig::new();
    started(&rig, CallSource::Tray);
    feed(&rig, 0, 2_000);
    rig.mono.advance(Duration::from_secs(4 * 3_600 - 1));
    rig.session.tick();
    assert!(rig.session.is_recording(), "4 h minus 1 s: still recording");
    rig.mono.advance(ms(1_000));
    rig.session.tick();
    assert!(!rig.session.is_recording(), "4 h: stopped");
    let meta = rig.only_meta();
    assert_eq!(meta["state"], json!("ready-to-transcribe"));
    assert_eq!(meta["stop_reason"], json!("max_length"));
    assert_eq!(
        rig.lines_named("call_stopped")[0].get("reason"),
        Some("max_length")
    );
    assert!(rig
        .shell
        .calls()
        .contains(&ShellCall::Notice(CallNotice::Stopped {
            reason: StopReason::MaxLength
        })));
}

#[test]
fn a_call_started_late_on_the_capture_clock_has_no_leading_silence() {
    // T-127 invariant "all stamps and the call start share one timeline" (validation r2,
    // V5): the call start is the source's `now()` and anchors each track's timeline. The
    // clock of a real source is the machine's uptime (QPC), never 0, so the fake's clock
    // is two minutes in before the start and the blocks are stamped from there. A track
    // places its first block at (stamp - start): with the right start the audio begins at
    // offset 0 and the stored track is as long as the call, not two minutes longer.
    // Bite (V5): `let start = CaptureStamp(0);` in `CallSession::open_tracks` prepends the
    // whole uptime as zeros to both tracks (length ~121 s, no tone in the first second).
    const UPTIME_MS: u64 = 120_000;
    let rig = CallRig::new();
    rig.source.set_stamp_ms(UPTIME_MS);
    started(&rig, CallSource::Tray);
    rig.source
        .feed_tone(Track::Mic, UPTIME_MS, UPTIME_MS + 1_000, 0.5);
    rig.source
        .feed_tone(Track::System, UPTIME_MS, UPTIME_MS + 1_000, 0.5);
    rig.source.set_stamp_ms(UPTIME_MS + 1_000);
    rig.session.stop(StopReason::User);
    for file in ["mic.opus", "system.opus"] {
        let samples = track_samples(&rig, file);
        assert!(
            samples.len() < 2 * 16_000,
            "{file}: the track is as long as the call, not the uptime: {} samples",
            samples.len()
        );
        assert!(
            rms_between(&samples, 100, 900) > 0.03,
            "{file}: the first audio is at offset 0, no leading zero fill"
        );
    }
}

// ---- T-142: CallShell::changed ------------------------------------------------------------
//
// Assumed trait method: `CallShell::changed(&self, root: &Path, id: &CallId)`, called AFTER the
// session lock is released, once at Started and once per stop on the one stop-notice path
// (worker and tick stops alike), never on Refused / AlreadyOn / AlreadyOff / a stop while off.
// `FakeShell::changed` records (root, id, lock held) and, when the lock is free, takes the lock
// itself (T-007 pattern).

/// The id text of the only call folder (the folder name is the call id).
fn only_id(rig: &CallRig) -> String {
    let folders = rig.folders();
    assert_eq!(folders.len(), 1, "exactly one call folder: {folders:?}");
    folders[0]
        .file_name()
        .expect("a folder name")
        .to_string_lossy()
        .into_owned()
}

/// `changed` was requested exactly `n` times, every time for the rig's one call under the
/// rig's root and after the lock.
#[track_caller]
fn assert_changes(rig: &CallRig, n: usize) {
    let id = only_id(rig);
    assert_eq!(
        rig.shell.changes(),
        vec![(rig.root.clone(), id); n],
        "changed(root, id) x{n}"
    );
    assert_eq!(
        rig.shell.change_held_flags(),
        vec![false; n],
        "changed runs after the session lock"
    );
}

#[test]
fn a_start_requests_one_changed_for_the_new_call() {
    // T-142 I6: Started -> one changed(root, id) of the new folder, after the lock. A repeated
    // on (AlreadyOn) adds none. Bite: no call at Started; called under the lock; called
    // twice; the id of another folder or the default root instead of the effective root.
    let rig = CallRig::new();
    started(&rig, CallSource::Tray);
    assert_changes(&rig, 1);
    assert_eq!(
        rig.session.toggle_record(true, CallSource::Hotkey),
        Toggled::AlreadyOn
    );
    assert_changes(&rig, 1);
    rig.session.stop(StopReason::User);
}

#[test]
fn every_stop_reason_requests_one_changed_more() {
    // T-142 I6: each StopReason path through `stop` (user, hotkey, exit, system end, sleep)
    // ends with exactly one more changed(root, id), after the lock; a second stop (the call
    // is already off) adds none. Bite: changed only on the user stop; changed in `stop`
    // and again in `notice_stopped`; changed skipped on a reason that has no notice.
    for reason in [
        StopReason::User,
        StopReason::Hotkey,
        StopReason::Exit,
        StopReason::SystemEnd,
        StopReason::Sleep,
    ] {
        let rig = CallRig::new();
        started(&rig, CallSource::Tray);
        feed(&rig, 0, 1_000);
        assert!(rig.session.stop(reason), "{reason:?}");
        assert_changes(&rig, 2);
        assert!(!rig.session.stop(reason), "{reason:?}: already off");
        assert_changes(&rig, 2);
    }
}

#[test]
fn a_toggle_off_requests_one_changed_and_a_second_off_none() {
    // T-142 I6: the Stopped path of toggle_record; AlreadyOff adds none.
    let rig = CallRig::new();
    started(&rig, CallSource::Tray);
    feed(&rig, 0, 1_000);
    assert_eq!(
        rig.session.toggle_record(false, CallSource::Tray),
        Toggled::Stopped
    );
    assert_changes(&rig, 2);
    assert_eq!(
        rig.session.toggle_record(false, CallSource::Tray),
        Toggled::AlreadyOff
    );
    assert_changes(&rig, 2);
}

#[test]
fn a_tick_stop_requests_one_changed_for_max_length_and_for_low_disk() {
    // T-142 I6: stops made on the tick thread (max_length, low_disk) never reach the worker,
    // so the hook sits on the one stop-notice path. Bite: changed only in the worker's stop.
    let rig = CallRig::new();
    started(&rig, CallSource::Tray);
    feed(&rig, 0, 2_000);
    rig.mono.advance(Duration::from_secs(4 * 3_600));
    rig.session.tick();
    assert!(!rig.session.is_recording(), "max_length stopped the call");
    assert_changes(&rig, 2);

    let rig = CallRig::with(quiet);
    started(&rig, CallSource::Tray);
    feed(&rig, 0, 2_000);
    rig.disk.set_free(100 * call_support::MB);
    tick_secs(&rig, 10);
    assert!(!rig.session.is_recording(), "low_disk stopped the call");
    assert_changes(&rig, 2);
}

#[test]
fn a_storage_error_stop_requests_one_changed() {
    // T-142 I6: a write failure stops on the next tick as storage_error (F-024: the mic's
    // write fails once). Bite: changed skipped on the storage-error path.
    let rig = CallRig::with_capacity(8_192, quiet);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    started(&rig, CallSource::Tray);
    rig.opener.fail_next_write("mic.opus");
    let mut at = 0;
    while rig.lines_named("call_storage_failed").is_empty() {
        assert!(at < 4_000, "the mic's first page write fails");
        rig.source.feed(Track::Mic, at, at + 80, 0.3);
        at += 80;
        drained(&rig, &[Track::Mic], at);
    }
    rig.session.tick();
    assert!(!rig.session.is_recording(), "the tick stopped the call");
    assert_changes(&rig, 2);
}

#[test]
fn a_refused_start_and_a_stop_while_off_request_no_changed() {
    // T-142 I6: nothing changed, nothing announced: a Refused start (root part), a stop and a
    // tick while off. Bite: changed called before the start is known to succeed.
    let rig = CallRig::new();
    rig.roots.refuse_next(UnwritableReason::NotAFolder);
    assert!(matches!(
        rig.session.toggle_record(true, CallSource::Tray),
        Toggled::Refused { .. }
    ));
    assert!(!rig.session.stop(StopReason::User));
    rig.session.tick();
    assert_eq!(rig.shell.changes(), vec![], "no change was announced");
}

#[test]
fn two_calls_announce_each_their_own_id() {
    // T-142 I6: the second call's changed carries the second folder's id, not a cached one.
    // Bite: the id remembered from the first start.
    let rig = CallRig::new();
    started(&rig, CallSource::Tray);
    feed(&rig, 0, 1_000);
    rig.session.stop(StopReason::User);
    started(&rig, CallSource::Tray);
    rig.session.stop(StopReason::User);
    let ids: Vec<String> = rig.shell.changes().into_iter().map(|(_, id)| id).collect();
    assert_eq!(ids.len(), 4, "{ids:?}");
    assert_eq!(ids[0], ids[1], "start and stop of the first call");
    assert_eq!(ids[2], ids[3], "start and stop of the second call");
    assert_ne!(ids[0], ids[2], "two calls, two ids");
    let folders: Vec<String> = rig
        .folders()
        .iter()
        .map(|p| p.file_name().expect("name").to_string_lossy().into_owned())
        .collect();
    assert_eq!(folders.len(), 2, "{folders:?}");
    assert!(folders.contains(&ids[0]) && folders.contains(&ids[2]));
}

// ---- T-139: the stop hand-off (`CallShell::call_ready`) ---------------------------------

/// What every stop that wrote meta ready-to-transcribe hands out (T-139 invariant): one
/// `call_ready` with the call's folder, after the lock (the fake's blocking
/// `is_recording()` read inside the call answers "off" instead of hanging), and after the
/// stop's own notice, so the user's "call saved" never trails a pass notice.
#[track_caller]
fn assert_handed_out_once(rig: &CallRig, name: &str) {
    assert!(!rig.session.is_recording(), "{name}: premise: stopped");
    assert_eq!(
        rig.only_meta()["state"],
        json!("ready-to-transcribe"),
        "{name}: premise"
    );
    assert_eq!(
        rig.shell.readied(),
        rig.folders(),
        "{name}: the call's dir, once"
    );
    assert_eq!(rig.shell.readied().len(), 1, "{name}");
    assert_eq!(
        rig.shell.ready_held_flags(),
        vec![false],
        "{name}: after the lock"
    );
    assert_eq!(
        rig.shell.ready_saw_off(),
        vec![true],
        "{name}: inside call_ready"
    );
    assert_eq!(
        rig.shell.order(),
        vec!["notice", "ready"],
        "{name}: the notice first, then the hand-off"
    );
}

#[test]
fn every_stop_by_request_hands_the_folder_to_the_shell_once() {
    // T-139 (B): user, hotkey, exit, system_end and sleep stops each call `call_ready`
    // exactly once with the call folder. Bite: no call, a call per path but `stop`, two
    // calls, a call inside the lock, the call before the notice, the wrong dir.
    for (how, reason, name) in [
        (Some(CallSource::Tray), StopReason::User, "user"),
        (Some(CallSource::Hotkey), StopReason::Hotkey, "hotkey"),
        (None, StopReason::Exit, "exit"),
        (None, StopReason::SystemEnd, "system_end"),
        (None, StopReason::Sleep, "sleep"),
    ] {
        let rig = CallRig::new();
        started(&rig, CallSource::Tray);
        feed(&rig, 0, 2000);
        rig.mono.advance(ms(2000));
        match how {
            Some(source) => assert_eq!(
                rig.session.toggle_record(false, source),
                Toggled::Stopped,
                "{name}"
            ),
            None => assert!(rig.session.stop(reason), "{name}"),
        }
        assert_handed_out_once(&rig, name);
    }
}

#[test]
fn a_max_length_stop_by_tick_hands_the_folder_to_the_shell_once() {
    // T-139 (B): the tick path (no `stop` call) hands out too. Bite: the hand-off only in
    // `CallSession::stop`.
    let rig = CallRig::new();
    started(&rig, CallSource::Tray);
    feed(&rig, 0, 2_000);
    rig.mono.advance(Duration::from_secs(4 * 3_600));
    rig.session.tick();
    assert_handed_out_once(&rig, "max_length");
    assert_eq!(rig.only_meta()["stop_reason"], json!("max_length"));
}

#[test]
fn a_low_disk_stop_by_tick_hands_the_folder_to_the_shell_once() {
    // T-139 (B): as above for the disk poll's stop. Bite: the hand-off only in `stop`.
    let rig = CallRig::with(quiet);
    started(&rig, CallSource::Tray);
    feed(&rig, 0, 2_000);
    rig.disk.set_free(100 * call_support::MB);
    tick_secs(&rig, 10);
    assert_handed_out_once(&rig, "low_disk");
    assert_eq!(rig.only_meta()["stop_reason"], json!("low_disk"));
}

#[test]
fn a_storage_error_stop_hands_nothing_to_the_shell() {
    // T-139 (B) failure branch: a write failure leaves meta `recording` (recovery's, T-147);
    // the folder must not reach the pass queue. Bite: the dir handed out whatever the
    // reason, or whenever `finish` ran. The mic write fails once (F-024).
    let rig = CallRig::with_capacity(8_192, quiet);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    started(&rig, CallSource::Tray);
    let both = [Track::Mic, Track::System];
    rig.source.feed_both(0, 4_000, 0.3, 0.2);
    rig.source.set_stamp_ms(4_000);
    rig.mono.advance(ms(4_000));
    drained(&rig, &both, 4_000);
    rig.opener.fail_next_write("mic.opus");
    rig.source.feed_both(4_000, 6_000, 0.3, 0.2);
    rig.source.set_stamp_ms(6_000);
    drained(&rig, &both, 6_000);
    assert!(
        wait(|| !rig.lines_named("call_storage_failed").is_empty()),
        "premise: the write failure is logged"
    );
    rig.session.tick();
    assert!(
        !rig.session.is_recording(),
        "premise: the tick stopped the call"
    );
    assert_eq!(rig.only_meta()["state"], json!("recording"), "premise");
    assert_eq!(rig.shell.order(), vec!["notice"], "only the stop notice");
    assert!(rig.shell.readied().is_empty());
}

#[test]
fn a_user_stop_after_a_write_failure_hands_nothing_to_the_shell() {
    // T-139 (B): the second path of the storage-error stop (the asked reason is `user`,
    // the writer's own fact wins): still no hand-off. Bite: the hand-off decided from the
    // asked reason.
    let rig = CallRig::with_capacity(8_192, quiet);
    started(&rig, CallSource::Tray);
    rig.opener.fail_next_write("mic.opus");
    rig.source.feed_both(0, 4_000, 0.3, 0.2);
    rig.source.set_stamp_ms(4_000);
    rig.mono.advance(ms(4_000));
    assert!(
        wait(|| !rig.lines_named("call_storage_failed").is_empty()),
        "premise: the write failure is logged"
    );
    assert_eq!(
        rig.session.toggle_record(false, CallSource::Tray),
        Toggled::Stopped
    );
    assert_eq!(rig.only_meta()["state"], json!("recording"), "premise");
    assert!(rig.shell.readied().is_empty());
}

#[test]
fn a_stop_whose_meta_write_fails_hands_nothing_to_the_shell() {
    // T-139 (B) failure branch: meta.json is a directory, so `finish`'s write fails once:
    // the stop still completes and notices, but meta stays `recording` on disk, and a
    // folder handed out would be passed while recovery sees it as recording. Bite: the dir
    // handed out whenever `finish` ran, the `write_meta` result ignored.
    let rig = CallRig::new();
    started(&rig, CallSource::Tray);
    feed(&rig, 0, 200);
    block_meta_writes(&rig);
    assert!(rig.session.stop(StopReason::User));
    assert_eq!(
        storage_failed_kinds(&rig),
        vec!["meta".to_string()],
        "premise"
    );
    assert!(!rig.session.is_recording(), "premise");
    assert!(rig.shell.readied().is_empty(), "{:?}", rig.shell.order());
}

#[test]
fn a_toggle_off_with_nothing_recording_hands_nothing_to_the_shell() {
    // T-139 (B): no call, no hand-off, for a toggle off and a stop alike. Bite: a call to
    // `call_ready` outside the stopped branch.
    let rig = CallRig::new();
    assert_eq!(
        rig.session.toggle_record(false, CallSource::Tray),
        Toggled::AlreadyOff
    );
    assert!(!rig.session.stop(StopReason::Exit));
    assert!(rig.shell.readied().is_empty());
    assert!(rig.shell.order().is_empty());
}

// ---- T-225: neither track is zero-filled over its queued blocks -------------------------

/// Subtitles and record on, a 300 Hz tone on both tracks for 400 ms; the writer then parks
/// inside one `audio` handle of `parked_track` while that track's 400..1400 ms are fed and
/// the other track's 400..1400 ms queue behind it; the monotonic clock moves 600 ms (more
/// than the 500 ms stall) and the writer is released. Returns the decoded (mic, system).
fn slow_handle_call(parked_track: Track) -> (Vec<f32>, Vec<f32>) {
    let other = match parked_track {
        Track::Mic => Track::System,
        Track::System => Track::Mic,
    };
    let rig = CallRig::with_capacity(8_192, quiet);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    started(&rig, CallSource::Tray);
    let both = [Track::Mic, Track::System];
    rig.source.feed_tone(Track::Mic, 0, 400, 0.5);
    rig.source.feed_tone(Track::System, 0, 400, 0.5);
    drained(&rig, &both, 400);

    let pause = rig.session.pause_writer();
    rig.subtitles.arm_park(parked_track);
    rig.source.feed_tone(parked_track, 400, 1_400, 0.5);
    drop(pause);
    assert!(
        wait(|| rig.subtitles.is_parked()),
        "premise: the writer is held inside a handle of the parked track"
    );
    rig.source.feed_tone(other, 400, 1_400, 0.5);
    rig.mono.advance(ms(600));
    rig.subtitles.release_park();
    drained(&rig, &both, 1_400);
    assert!(rig.session.stop(StopReason::User));
    (
        track_samples(&rig, "mic.opus"),
        track_samples(&rig, "system.opus"),
    )
}

/// No 100 ms window of `samples` in 400..1300 ms is (nearly) silent where a tone was fed.
#[track_caller]
fn no_zero_filled_span(label: &str, samples: &[f32]) {
    let rms: Vec<f32> = (4..13)
        .map(|w| rms_between(samples, w * 100, w * 100 + 100))
        .collect();
    assert!(
        rms.iter().all(|r| *r >= 0.05),
        "{label}: a tone was fed over 400..1400 ms, but the 100 ms windows from 400 ms have \
         RMS {rms:?} (zero-filled over queued blocks)"
    );
}

/// A block is 20 ms of 16 kHz samples.
const ONE_BLOCK: usize = 320;

#[test]
fn a_slow_handle_of_one_track_does_not_zero_fill_the_other_tracks_queued_blocks() {
    // T-225 Acceptance 2 and the failure branch: the writer is held 600 ms (mono) inside
    // one System handle while the Mic's real blocks queue; `Writer::advance` must not take
    // the Mic as stalled (its channel is not empty) and zero-fill it up to the System's
    // last_end - 200 ms. Today the Mic reads 0.000 RMS over ~400..1200 ms and is ~1439 ms
    // long (F-037's re-anchor drift). Bite: `advance` judging a stall from the writer's
    // last take alone, without reading the track's channel first.
    let (mic, system) = slow_handle_call(Track::System);
    no_zero_filled_span("mic", &mic);
    no_zero_filled_span("system", &system);
    assert!(
        mic.len().abs_diff(system.len()) <= ONE_BLOCK,
        "the tracks differ in length: mic {} ms, system {} ms",
        mic.len() / 16,
        system.len() / 16
    );
}

#[test]
fn a_slow_mic_handle_does_not_zero_fill_the_system_tracks_queued_blocks() {
    // T-225 mirror guard (hypothesis 1, refuted): the writer held inside a Mic handle while
    // the System queues. Green today and must stay green: the System loop of `drain` always
    // ends on an empty read just before `advance`.
    let (mic, system) = slow_handle_call(Track::Mic);
    no_zero_filled_span("mic", &mic);
    no_zero_filled_span("system", &system);
    assert!(
        mic.len().abs_diff(system.len()) <= ONE_BLOCK,
        "the tracks differ in length: mic {} ms, system {} ms",
        mic.len() / 16,
        system.len() / 16
    );
}

#[test]
fn a_live_track_that_delivered_nothing_for_500_ms_is_still_advanced() {
    // T-225 guard (I9, must stay green): the drain-before-advance fix reads a track's
    // channel first, but a live track whose channel is EMPTY and whose last event is 500 ms
    // old is still taken as stalled and zero-filled to the other track's last_end - 200 ms.
    // Only the Mic delivers (2 s of tone); after the clock moves 600 ms the System file,
    // which held only its headers, grows by the written zeros. Bite: `advance` never
    // filling a live stalled track (only a lost one).
    let rig = CallRig::with_capacity(8_192, quiet);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    started(&rig, CallSource::Tray);
    rig.source.feed_tone(Track::Mic, 0, 2_000, 0.5);
    drained(&rig, &[Track::Mic], 2_000);
    let before = track_sizes(&rig)[1];
    rig.mono.advance(ms(600));
    assert!(
        wait(|| track_sizes(&rig)[1] > before),
        "the silent System track is zero-filled behind the Mic (stored size stayed {before})"
    );
}

// ---- T-273: a command is answered while one track's channel never empties --------------

/// The refill feeds this many Mic blocks at most, then disarms itself (a red run ends).
const OVERLOAD_LIMIT: usize = 50 * 64;
/// A command is answered within this many refilled blocks. The fix needs about
/// 2 x 64 (round budget) + 66 (pre-drain, capacity + 3) plus the blocks handled before the
/// command reaches the writer; the unbounded code needs all OVERLOAD_LIMIT.
const ANSWER_BOUND: usize = 20 * 64;

/// Subtitles on (record on when `record`), a 300 Hz tone on both tracks for 400 ms, handled.
fn overload_rig(record: bool) -> CallRig {
    let rig = CallRig::with_capacity(64, quiet);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    if record {
        started(&rig, CallSource::Tray);
    }
    let both = [Track::Mic, Track::System];
    rig.source.feed_tone(Track::Mic, 0, 400, 0.5);
    rig.source.feed_tone(Track::System, 0, 400, 0.5);
    drained(&rig, &both, 400);
    rig
}

/// Runs `act` on a helper thread while the Mic channel never reads empty: the Mic refill is
/// armed with one block queued, the writer is inside its rounds (the refill has fed 10
/// blocks), then `act` sends its command. Returns `act`'s result, the blocks the refill fed
/// between the start of `act` and its return, and whether the refill was still armed then
/// (no wall clock: the writer's own handles are the measure).
fn under_overload<R: Send>(
    rig: &CallRig,
    act: impl FnOnce(&voicen_core::call::session::CallSession) -> R + Send,
) -> (R, usize, bool) {
    under_overload_on(Track::Mic, rig, act)
}

/// `under_overload` with the refilled track chosen (the bounds hold per track).
fn under_overload_on<R: Send>(
    track: Track,
    rig: &CallRig,
    act: impl FnOnce(&voicen_core::call::session::CallSession) -> R + Send,
) -> (R, usize, bool) {
    rig.subtitles
        .arm_refill(track, &rig.source, 420, OVERLOAD_LIMIT);
    rig.source.feed_tone(track, 400, 420, 0.5);
    assert!(
        wait(|| rig.subtitles.refilled() >= 10),
        "premise: the writer is handling the refilled Mic blocks"
    );
    // The base count is taken once the helper's command is in flight (the helper holds the
    // session lock, waiting for the writer's answer), not at the helper's start: how long
    // the thread took to get scheduled no longer counts toward the bound (r1 #2).
    let done = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        let helper = scope.spawn(|| {
            let result = act(&rig.session);
            let end = rig.subtitles.refilled();
            let armed = rig.subtitles.refill_armed();
            done.store(true, std::sync::atomic::Ordering::SeqCst);
            (result, end, armed)
        });
        assert!(
            wait(|| done.load(std::sync::atomic::Ordering::SeqCst)
                || rig.session.try_is_recording().is_none()),
            "premise: the command holds the session lock, waiting for the writer"
        );
        let base = rig.subtitles.refilled();
        assert!(
            base < OVERLOAD_LIMIT / 2,
            "premise: the command is in flight well inside the refill ({base} blocks fed)"
        );
        let (result, end, armed) = helper.join().expect("the helper thread");
        (result, end.saturating_sub(base), armed)
    })
}

#[track_caller]
fn answered_within_the_bound(what: &str, refilled: usize, armed: bool) {
    assert!(
        armed && refilled < ANSWER_BOUND,
        "{what}: answered only after {refilled} refilled Mic blocks (bound {ANSWER_BOUND}, \
         the refill limit {OVERLOAD_LIMIT}; still armed: {armed}): the writer did not get back \
         to its inbox while the Mic channel never emptied"
    );
}

#[test]
fn a_record_off_under_subtitles_is_answered_while_one_tracks_channel_never_empties() {
    // T-273 Acceptance 1, the failure branch (decisions #380 (a)) and 3: record off
    // (Command::Detach) while subtitles run and the Mic channel is refilled by every
    // handle. The command is read within the round budget (it is today never read: the
    // round's drain loops until an empty read) and its pre-drain reads at most
    // capacity + 3 events per track (today `while self.drain() {}` never ends), so the call
    // ends cleanly: no zero-filled 100 ms window over the fed tone, no drops (the refill
    // is 1:1). Bite: the round budget removed (the command is never read), the pre-drain
    // left unbounded (the command never gets past it), `advance`'s drain unbounded.
    let rig = overload_rig(true);
    let (stopped, _, _) = under_overload(&rig, |s| s.stop(StopReason::User));
    rig.subtitles.disarm_refill();
    assert!(stopped, "the stop ended the call");
    assert!(!rig.session.is_recording());
    assert!(rig.session.is_subtitles(), "subtitles keep running");
    let meta = rig.only_meta();
    assert_eq!(meta["state"], json!("ready-to-transcribe"));
    assert_eq!(
        meta["drops"],
        json!([]),
        "a 1:1 refill never overflows the channel"
    );
    // The file ends where the writer handled the Detach: the blocks the writer handled
    // before it read the command (the refill goes on after the answer, unrecorded).
    let mic = track_samples(&rig, "mic.opus");
    let ms_long = mic.len() / 16;
    let handled = ms_long.saturating_sub(400) / 20;
    assert!(
        handled < ANSWER_BOUND,
        "the Detach was answered only after {handled} refilled Mic blocks were recorded \
         (bound {ANSWER_BOUND}, the refill limit {OVERLOAD_LIMIT}): the writer did not get \
         back to its inbox while the Mic channel never emptied"
    );
    assert!(
        ms_long >= 1_000,
        "the pre-drain wrote the queued blocks: the Mic is {ms_long} ms long"
    );
    let rms: Vec<f32> = (4..ms_long / 100 - 1)
        .map(|w| rms_between(&mic, w * 100, w * 100 + 100))
        .collect();
    assert!(
        rms.iter().all(|r| *r >= 0.05),
        "a tone was fed over every block, but the 100 ms windows have RMS {rms:?}"
    );
    rig.session.toggle_subtitles(false, CallSource::Switch);
}

#[test]
fn a_record_off_under_subtitles_is_answered_while_the_system_channel_never_empties() {
    // T-273 Acceptance 1 for the System track: the round budget and the command pre-drain
    // bound each track. Bite: `drain`'s System drain unbounded (the command is never
    // read), the pre-drain's System drain unbounded (it never ends).
    let rig = overload_rig(true);
    let (stopped, refilled, armed) =
        under_overload_on(Track::System, &rig, |s| s.stop(StopReason::User));
    rig.subtitles.disarm_refill();
    answered_within_the_bound("record off (System refill)", refilled, armed);
    assert!(stopped, "the stop ended the call");
    assert!(!rig.session.is_recording());
    assert_eq!(rig.only_meta()["drops"], json!([]));
    rig.session.toggle_subtitles(false, CallSource::Switch);
}

#[test]
fn a_subtitles_off_toggle_is_answered_while_one_tracks_channel_never_empties() {
    // T-273 Acceptance 2 (a subtitles toggle): Command::Subtitles(false) with the call
    // still recording, under the same refill. Bite: the round budget removed or the
    // pre-drain unbounded.
    let rig = overload_rig(true);
    let (toggled, refilled, armed) =
        under_overload(&rig, |s| s.toggle_subtitles(false, CallSource::Switch));
    rig.subtitles.disarm_refill();
    answered_within_the_bound("subtitles off", refilled, armed);
    assert_eq!(toggled, Toggled::Stopped);
    assert!(!rig.session.is_subtitles());
    assert!(rig.session.is_recording(), "the call keeps recording");
    assert!(rig.session.stop(StopReason::User));
    assert_eq!(rig.only_meta()["drops"], json!([]));
}

#[test]
fn a_record_on_under_subtitles_is_answered_while_one_tracks_channel_never_empties() {
    // T-273 Acceptance 2 (Command::Attach, record on while subtitles run), same refill.
    // Bite: the round budget removed or the pre-drain unbounded.
    let rig = overload_rig(false);
    let (toggled, refilled, armed) =
        under_overload(&rig, |s| s.toggle_record(true, CallSource::Tray));
    rig.subtitles.disarm_refill();
    answered_within_the_bound("record on", refilled, armed);
    assert_eq!(toggled, Toggled::Started);
    assert!(rig.session.is_recording());
    assert!(rig.session.stop(StopReason::User));
    assert_eq!(rig.only_meta()["drops"], json!([]));
    rig.session.toggle_subtitles(false, CallSource::Switch);
}

#[test]
fn a_device_loss_behind_more_than_a_round_of_queued_blocks_keeps_its_place_and_gap() {
    // T-273 review round 1 #1 (I9): the writer is parked while 130 blocks per track (more
    // than ROUND_BATCH = 64) queue, a `Lost` is queued behind them at 3000 ms and the
    // device thread reopens the track; the audio resumes at 3200 ms. When the writer runs,
    // `round` must reach the `Lost` before it applies the reopen: the entry is at ~3000 ms
    // with the real ~200 ms gap, the `call_device` line says the same. Today (the bounded
    // drain) the reopen is applied first, finds no gap and opens one at position 0, so the
    // entry is at 0 ms with the whole call before the loss as its gap.
    // Bite: `round` applying the collected outcomes without draining their track up to
    // its `Lost` (a bounded drain only), for either track.
    for track in [Track::Mic, Track::System] {
        let other = match track {
            Track::Mic => Track::System,
            Track::System => Track::Mic,
        };
        let tag = format!("{track:?}");
        let rig = CallRig::with_capacity(1_024, quiet);
        rig.session.toggle_subtitles(true, CallSource::Switch);
        started(&rig, CallSource::Tray);
        let both = [Track::Mic, Track::System];
        rig.source.feed_tone(Track::Mic, 0, 400, 0.5);
        rig.source.feed_tone(Track::System, 0, 400, 0.5);
        drained(&rig, &both, 400);

        let pause = rig.session.pause_writer();
        rig.source.feed_tone(track, 400, 3_000, 0.5);
        rig.source.feed_tone(other, 400, 3_000, 0.5);
        rig.source.set_stamp_ms(3_000);
        rig.source.lose(track, LossCause::NotAvailable, 3_000);
        assert!(
            wait(|| rig.source.ok_opens(track) == 2),
            "{tag}: the track is reopened while the writer is parked"
        );
        rig.source.feed_tone(track, 3_200, 3_400, 0.5);
        rig.source.feed_tone(other, 3_000, 3_400, 0.5);
        drop(pause);
        assert!(
            wait(|| device_lines(&rig).len() == 1 && meta_changes(&rig).len() == 1),
            "{tag}: one line and one entry: {:?} / {:?}",
            device_lines(&rig),
            meta_changes(&rig)
        );
        assert!(rig.session.stop(StopReason::User));

        let changes = meta_changes(&rig);
        assert_eq!(changes.len(), 1, "{tag}: {changes:?}");
        let entry = &changes[0];
        assert_eq!(
            entry["track"],
            json!(format!("{track:?}").to_lowercase()),
            "{tag}"
        );
        let at_ms = entry["at_ms"].as_u64().expect("at_ms");
        assert!(
            (2_950..=3_050).contains(&at_ms),
            "{tag}: the loss was at ~3000 ms: {entry}"
        );
        let gap_ms = entry["gap_ms"].as_u64().expect("gap_ms");
        assert!(
            (150..=250).contains(&gap_ms),
            "{tag}: the real gap is ~200 ms: {entry}"
        );
        let lines = device_lines(&rig);
        assert_eq!(lines.len(), 1, "{tag}: {lines:?}");
        assert_eq!(
            lines[0].get("gap_ms"),
            Some(gap_ms.to_string().as_str()),
            "{tag}: the line and the entry agree"
        );
    }
}

#[test]
fn a_device_loss_kept_in_the_flag_behind_a_full_channel_keeps_its_place_and_gap() {
    // T-273 review round 2 #1 (decisions #393 (a)), I9: capacity 64, subtitles and record
    // on, 400 ms handled, the writer parked while exactly 64 Mic blocks queue (400..1680
    // ms: the channel is full), `lose(Mic)` at 1680 ms does not fit and is kept in the
    // flag, the device thread reopens the track, and a 1:1 Mic refill (one block per
    // handled block, from 1900 ms) keeps the channel from ever reading empty. `block` must
    // deliver the flagged loss ahead of the new stream's blocks, so that `round` reaches it
    // within the round budget (the channel holds capacity + 1 events here, the queue and the flagged loss): the entry is at ~1680 ms with its real gap (>= 220 ms), the
    // `call_device` line says the same. Today the blocks go into the queue ahead of the
    // flag, the reopen is applied first and the entry is at 0 ms with the whole call
    // before the loss as its gap (the reviewer's log: at_ms 0, gap_ms 3220).
    // Bite: `ChannelSink::block` not delivering the flag before its block; the flag
    // delivered after the block.
    let rig = CallRig::with_capacity(64, quiet);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    started(&rig, CallSource::Tray);
    let both = [Track::Mic, Track::System];
    rig.source.feed_tone(Track::Mic, 0, 400, 0.5);
    rig.source.feed_tone(Track::System, 0, 400, 0.5);
    drained(&rig, &both, 400);

    let pause = rig.session.pause_writer();
    rig.source.feed_tone(Track::Mic, 400, 1_680, 0.5); // 64 blocks: the channel is full
    rig.source.set_stamp_ms(1_680);
    rig.source.lose(Track::Mic, LossCause::NotAvailable, 1_680);
    assert!(
        wait(|| rig.source.ok_opens(Track::Mic) == 2),
        "the track is reopened while the writer is parked"
    );
    rig.subtitles
        .arm_refill(Track::Mic, &rig.source, 1_900, OVERLOAD_LIMIT);
    drop(pause);
    // Once the 64 queued blocks are handled the refill has fed what it could (with the fix
    // its blocks go into the loss and the drops ahead of them and are counted); the device
    // thread's stream goes on with one block per poll until the change is written.
    let mut at = 1_900;
    let settled = wait(|| {
        if rig.subtitles.refilled() >= 64 {
            rig.source.feed_tone(Track::Mic, at, at + 20, 0.5);
            at += 20;
        }
        device_lines(&rig).len() == 1 && meta_changes(&rig).len() == 1
    });
    rig.subtitles.disarm_refill();
    assert!(
        settled,
        "one line and one entry: {:?} / {:?}",
        device_lines(&rig),
        meta_changes(&rig)
    );
    assert!(rig.session.stop(StopReason::User));

    let changes = meta_changes(&rig);
    assert_eq!(changes.len(), 1, "{changes:?}");
    let entry = &changes[0];
    assert_eq!(entry["track"], json!("mic"));
    let at_ms = entry["at_ms"].as_u64().expect("at_ms");
    assert!(
        (1_630..=1_730).contains(&at_ms),
        "the loss was at ~1680 ms: {entry}"
    );
    let gap_ms = entry["gap_ms"].as_u64().expect("gap_ms");
    // The gap ends at the first block the channel took after the loss: at the earliest the
    // refill's 1900 ms (>= 220 ms), at the latest the last block fed by either source, the
    // loop above (blocks up to `at`) or the refill (one block per handled block, from
    // 1900 ms; its blocks can lie past `at`). `refilled` is read after the stop returned
    // and the refill was disarmed, so no block is fed any more: the bound is fixed, not a
    // guess. Not the whole call before the loss (the symptom: at_ms 0, gap 3220).
    let last_fed_end = at.max(1_900 + 20 * rig.subtitles.refilled() as u64);
    assert!(
        gap_ms >= 150 && at_ms + gap_ms <= last_fed_end + 20,
        "the gap runs from the loss to a block fed after it (last fed block ends at \
         {last_fed_end} ms): {entry}"
    );
    let lines = device_lines(&rig);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(
        lines[0].get("gap_ms"),
        Some(gap_ms.to_string().as_str()),
        "the line and the entry agree"
    );
}

#[test]
fn two_device_losses_behind_a_full_channel_give_two_device_changes() {
    // T-278 (decisions #411 Q1 (a)), I9: same rig as the flag test above (capacity 64, the
    // writer parked while 64 Mic blocks fill the channel), but the mic is lost, reopened,
    // lost again and reopened again while the channel stays full. The second loss finds the
    // first one kept in the flag. One entry and one `call_device` line per change: both at
    // the gap's `at_ms` (the older loss's, ~1680 ms), each with its own `to`, the earlier
    // one with `gap_ms` 0 and the last one with the whole gap; none at 0 ms. Today the
    // second loss overwrites the first: one `Lost`, so one entry (the second change's `to`)
    // or an extra entry at 0 ms.
    // Bite: `ChannelSink::lost` overwriting the flagged loss; the merged count not reaching
    // the writer; the writer opening one gap per `Lost` whatever `merged`.
    let rig = CallRig::with_capacity(64, quiet);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    started(&rig, CallSource::Tray);
    let both = [Track::Mic, Track::System];
    rig.source.feed_tone(Track::Mic, 0, 400, 0.5);
    rig.source.feed_tone(Track::System, 0, 400, 0.5);
    drained(&rig, &both, 400);

    let pause = rig.session.pause_writer();
    rig.source.feed_tone(Track::Mic, 400, 1_680, 0.5); // 64 blocks: the channel is full
    rig.source.set_stamp_ms(1_680);
    rig.source.lose(Track::Mic, LossCause::NotAvailable, 1_680);
    assert!(
        wait(|| rig.source.ok_opens(Track::Mic) == 2),
        "the first reopen happens while the writer is parked"
    );
    rig.source.set_stamp_ms(1_700);
    rig.source.lose(Track::Mic, LossCause::Other, 1_700);
    assert!(
        wait(|| rig.source.ok_opens(Track::Mic) == 3),
        "the second reopen happens while the writer is parked"
    );
    drop(pause);
    let mut at = 1_900;
    let settled = wait(|| {
        rig.source.feed_tone(Track::Mic, at, at + 20, 0.5);
        at += 20;
        device_lines(&rig).len() == 2 && meta_changes(&rig).len() == 2
    });
    assert!(
        settled,
        "two lines and two entries: {:?} / {:?}",
        device_lines(&rig),
        meta_changes(&rig)
    );
    assert!(rig.session.stop(StopReason::User));

    let changes = meta_changes(&rig);
    assert_eq!(changes.len(), 2, "{changes:?}");
    for entry in &changes {
        assert_eq!(entry["track"], json!("mic"), "{entry}");
        let at_ms = entry["at_ms"].as_u64().expect("at_ms");
        assert!(
            (1_630..=1_730).contains(&at_ms),
            "the first loss was at ~1680 ms, none at 0 ms: {entry}"
        );
    }
    assert_eq!(changes[0]["at_ms"], changes[1]["at_ms"], "{changes:?}");
    assert_eq!(
        changes[0]["to"],
        json!(reopened_id(Track::Mic, 2)),
        "{changes:?}"
    );
    assert_eq!(
        changes[1]["to"],
        json!(reopened_id(Track::Mic, 3)),
        "{changes:?}"
    );
    assert_eq!(changes[0]["gap_ms"], json!(0), "{changes:?}");
    let gap_ms = changes[1]["gap_ms"].as_u64().expect("gap_ms");
    assert!(
        gap_ms >= 150,
        "the last change carries the whole gap: {changes:?}"
    );
    let lines = device_lines(&rig);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[0].get("gap_ms"), Some("0"), "{lines:?}");
    assert_eq!(
        lines[1].get("gap_ms"),
        Some(gap_ms.to_string().as_str()),
        "{lines:?}"
    );
}

#[test]
fn a_queued_device_loss_and_two_more_folded_behind_it_give_three_device_changes() {
    // T-278 failure-branch bite (mutant 12): a `Lost` that counts a folded loss reaches the
    // writer while a gap from an earlier, plain `Lost` is still open. Capacity 64, the writer
    // parked while 63 Mic blocks and the first loss (it fits) fill the channel; the second
    // loss is kept in the flag and the third folds into it (`merged` 1). Three reopens, so
    // three entries and three `call_device` lines, all at the first loss's `at_ms` (~1660 ms),
    // the first two with `gap_ms` 0 and the last with the whole gap; none at 0 ms, each with
    // its own `to`.
    // Bite: the writer not adding `merged` to the reopens a still-open gap awaits.
    let rig = CallRig::with_capacity(64, quiet);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    started(&rig, CallSource::Tray);
    let both = [Track::Mic, Track::System];
    rig.source.feed_tone(Track::Mic, 0, 400, 0.5);
    rig.source.feed_tone(Track::System, 0, 400, 0.5);
    drained(&rig, &both, 400);

    let pause = rig.session.pause_writer();
    rig.source.feed_tone(Track::Mic, 400, 1_660, 0.5); // 63 blocks
    rig.source.set_stamp_ms(1_660);
    rig.source.lose(Track::Mic, LossCause::NotAvailable, 1_660); // fits: the queue is full
    assert!(
        wait(|| rig.source.ok_opens(Track::Mic) == 2),
        "the first reopen happens while the writer is parked"
    );
    rig.source.set_stamp_ms(1_680);
    rig.source.lose(Track::Mic, LossCause::Other, 1_680); // kept in the flag
    assert!(
        wait(|| rig.source.ok_opens(Track::Mic) == 3),
        "the second reopen happens while the writer is parked"
    );
    rig.source.set_stamp_ms(1_700);
    rig.source.lose(Track::Mic, LossCause::Invalidated, 1_700); // folded into it
    assert!(
        wait(|| rig.source.ok_opens(Track::Mic) == 4),
        "the third reopen happens while the writer is parked"
    );
    drop(pause);
    let mut at = 1_900;
    let settled = wait(|| {
        rig.source.feed_tone(Track::Mic, at, at + 20, 0.5);
        at += 20;
        device_lines(&rig).len() == 3 && meta_changes(&rig).len() == 3
    });
    assert!(
        settled,
        "three lines and three entries: {:?} / {:?}",
        device_lines(&rig),
        meta_changes(&rig)
    );
    assert!(rig.session.stop(StopReason::User));

    let changes = meta_changes(&rig);
    assert_eq!(changes.len(), 3, "{changes:?}");
    for entry in &changes {
        let at_ms = entry["at_ms"].as_u64().expect("at_ms");
        assert!(
            (1_610..=1_710).contains(&at_ms),
            "the first loss was at ~1660 ms, none at 0 ms: {entry}"
        );
        assert_eq!(entry["at_ms"], changes[0]["at_ms"], "{changes:?}");
    }
    for (i, n) in [2usize, 3, 4].into_iter().enumerate() {
        assert_eq!(
            changes[i]["to"],
            json!(reopened_id(Track::Mic, n)),
            "{changes:?}"
        );
    }
    assert_eq!(changes[0]["gap_ms"], json!(0), "{changes:?}");
    assert_eq!(changes[1]["gap_ms"], json!(0), "{changes:?}");
    let gap_ms = changes[2]["gap_ms"].as_u64().expect("gap_ms");
    assert!(
        gap_ms >= 150,
        "the last change carries the gap: {changes:?}"
    );
    assert_eq!(device_lines(&rig).len(), 3);
}

#[test]
fn a_record_off_under_subtitles_accounts_the_drop_pending_behind_a_full_channel() {
    // T-273 review round 2 (mutant 07), I7: the Mic channel (capacity 4) is full with 4
    // queued blocks and 3 more were dropped: the drop is pending in the counter, behind the
    // queued events (capacity + 1 reads in all). The Detach reaches the writer in that
    // state, with subtitles keeping the writer alive after it. The command pre-drain must
    // read the pending `Dropped` too, so it is handled under the old state: one
    // `call_track_dropped` line and one `drops[]` entry (3 blocks, 60 ms) and the file
    // holds the 4 blocks and the 60 ms of exact silence.
    // Bite: a pre-drain budget of the channel capacity alone, without the pending events
    // (the drop is read after the Detach, with no recording: never accounted).
    let rig = CallRig::with_capacity(4, |_| {});
    rig.session.toggle_subtitles(true, CallSource::Switch);
    started(&rig, CallSource::Tray);
    let pause = rig.session.pause_writer();
    rig.source.feed_tone(Track::Mic, 0, 140, 0.5);
    let stopped = std::thread::scope(|scope| {
        let helper = scope.spawn(|| rig.session.stop(StopReason::User));
        assert!(
            wait(|| rig.session.try_is_recording().is_none()),
            "premise: the stop holds the session lock, waiting for the parked writer"
        );
        drop(pause);
        helper.join().expect("the helper thread")
    });
    assert!(stopped);
    let lines = rig.lines_named("call_track_dropped");
    assert_eq!(lines.len(), 1, "one drop line: {lines:?}");
    assert_eq!(lines[0].get("blocks"), Some("3"));
    assert_eq!(lines[0].get("ms"), Some("60"));
    let drops = rig.only_meta()["drops"].clone();
    assert_eq!(drops.as_array().map(Vec::len), Some(1), "{drops}");
    assert_eq!(drops[0]["blocks"], json!(3));
    assert_eq!(drops[0]["ms"], json!(60));
    let mic = track_samples(&rig, "mic.opus");
    assert!(
        mic.len() / 16 >= 140 - 20,
        "the 4 blocks and the zero-filled drop are in the file: {} ms",
        mic.len() / 16
    );
    rig.session.toggle_subtitles(false, CallSource::Switch);
}

#[test]
fn a_record_off_under_subtitles_accounts_the_drop_counted_behind_a_flagged_loss() {
    // T-273 review round 3 #1 (decisions #394 (a)), I7 / I13: the Mic channel (capacity 4)
    // is full with 4 queued blocks, 1 more block was dropped (a drop before the loss), the
    // loss at 100 ms did not fit and is kept in the flag, and 2 blocks after the reopen were
    // dropped behind it (counted in `dropped_after`). The track holds capacity + 3 events:
    // the queue, the pending drop, the flagged loss, the drops behind it. The Detach reaches
    // the writer in that state; the command pre-drain must read all of them under the old
    // state: two `call_track_dropped` lines and two `drops[]` entries (1 block 20 ms, 2
    // blocks 40 ms). Before the fix it read capacity + 2, so the drop behind the loss is handled
    // after the detach: no line, no entry.
    // Bite: `PENDING_EVENTS` = 2 (mutant 17); a pre-drain budget without the pending events
    // (mutant 07).
    let rig = CallRig::with_capacity(4, |_| {});
    rig.session.toggle_subtitles(true, CallSource::Switch);
    started(&rig, CallSource::Tray);
    let pause = rig.session.pause_writer();
    rig.source.feed_tone(Track::Mic, 0, 100, 0.5); // 5 blocks: 4 queued, 1 dropped
    rig.source.set_stamp_ms(100);
    rig.source.lose(Track::Mic, LossCause::NotAvailable, 100);
    assert!(
        wait(|| rig.source.ok_opens(Track::Mic) == 2),
        "the track is reopened while the writer is parked"
    );
    rig.source.feed_tone(Track::Mic, 100, 140, 0.5); // 2 blocks behind the flagged loss
    let stopped = std::thread::scope(|scope| {
        let helper = scope.spawn(|| rig.session.stop(StopReason::User));
        assert!(
            wait(|| rig.session.try_is_recording().is_none()),
            "premise: the stop holds the session lock, waiting for the parked writer"
        );
        drop(pause);
        helper.join().expect("the helper thread")
    });
    assert!(stopped);
    let lines = rig.lines_named("call_track_dropped");
    assert_eq!(lines.len(), 2, "both drops are logged: {lines:?}");
    let drops = rig.only_meta()["drops"].clone();
    assert_eq!(drops.as_array().map(Vec::len), Some(2), "{drops}");
    let blocks: u64 = drops
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["blocks"].as_u64().expect("blocks"))
        .sum();
    assert_eq!(
        blocks, 3,
        "1 block before the loss and 2 behind it: {drops}"
    );
    rig.session.toggle_subtitles(false, CallSource::Switch);
}

#[test]
fn a_record_off_under_subtitles_writes_every_block_queued_before_it() {
    // T-273 Acceptance 3 / decisions #380 (a), characterization of today's behaviour that
    // the fix must keep: 50 Mic and 50 System blocks (under the capacity 64) are queued
    // behind the parked writer when the Detach is sent; its pre-drain handles all of them
    // under the old state, so they are in the file and none is a counted drop. Green today.
    // Bite: the command applied without its pre-drain (Option C: the queued tail is lost
    // uncounted).
    let rig = overload_rig(true);
    let pause = rig.session.pause_writer();
    rig.source.feed_tone(Track::Mic, 400, 1_400, 0.5);
    rig.source.feed_tone(Track::System, 400, 1_400, 0.5);
    let stopped = std::thread::scope(|scope| {
        let helper = scope.spawn(|| rig.session.stop(StopReason::User));
        assert!(
            wait(|| rig.session.try_is_recording().is_none()),
            "premise: the stop holds the session lock, waiting for the parked writer"
        );
        drop(pause);
        helper.join().expect("the helper thread")
    });
    assert!(stopped);
    assert_eq!(rig.only_meta()["drops"], json!([]));
    for file in ["mic.opus", "system.opus"] {
        let samples = track_samples(&rig, file);
        assert!(
            samples.len() / 16 >= 1_400 - 20,
            "{file}: the blocks queued before the stop are in the file ({} ms of 1400)",
            samples.len() / 16
        );
    }
    rig.session.toggle_subtitles(false, CallSource::Switch);
}

// ---- T-248: a record start on running subtitles names the devices open now --------------

/// `meta.json` `tracks[].endpoint` of `track` in the only call folder.
fn meta_endpoint(meta: &Value, track: &str) -> Value {
    meta["tracks"]
        .as_array()
        .and_then(|ts| ts.iter().find(|t| t["track"] == json!(track)))
        .map_or(Value::Null, |t| t["endpoint"].clone())
}

/// Subtitles run on `rig`, both tracks delivered 1 s, then `track`'s stream dies at 1 s and
/// is reopened (the second open, another endpoint). The device thread has sent its
/// `Reopened` outcome before this returns: `ok_opens` counts the open before the outcome
/// goes out, so the wait is followed by `polled` (the thread polls again only after the
/// attempt), which queues the outcome ahead of any later `Command::Attach`.
fn subtitles_with_a_reopened_track(rig: &CallRig, track: Track) {
    assert_eq!(
        rig.session.toggle_subtitles(true, CallSource::Switch),
        Toggled::Started
    );
    rig.source.feed_both(0, 1_000, 0.3, 0.1);
    assert!(
        consumer_has(rig, fed(0, 1_000)),
        "premise: both tracks flow"
    );
    rig.source.set_stamp_ms(1_000);
    rig.source.lose(track, LossCause::NotAvailable, 1_000);
    assert!(
        wait(|| rig.source.ok_opens(track) == 2),
        "premise: the track is reopened"
    );
    polled(rig);
    rig.source.feed(track, 1_200, 1_400, 0.1);
}

#[test]
fn record_on_after_a_reopen_under_subtitles_names_the_reopened_devices() {
    // T-248 Acceptance 1, 3, 4: subtitles on, the system stream dies and is reopened on
    // another endpoint (record off: silent, D6), then record is turned on. The call names the
    // device open now: `call_started system=` and `meta.json` `tracks[system].endpoint` are
    // the reopened id; the mic keeps its first id; the pre-call reopen is the call's start
    // fact, so no `call_device` line and no `device_changes` entry (I9 is for changes during
    // the call).
    // Bite: the captures' first-open ids kept (today); the Attach not taking the writer's
    // endpoint for the system track; the mic named from the system's; a reopen that happened
    // before the call logged as a change of the call.
    let rig = CallRig::with_capacity(16_384, quiet);
    subtitles_with_a_reopened_track(&rig, Track::System);
    started(&rig, CallSource::Tray);
    rig.source.feed(Track::Mic, 1_000, 1_400, 0.3);
    rig.session.stop(StopReason::User);

    let new_id = reopened_id(Track::System, 2);
    let started_lines = rig.lines_named("call_started");
    assert_eq!(started_lines.len(), 1, "{:?}", rig.call_lines());
    assert_eq!(
        started_lines[0].get("system"),
        Some(new_id.as_str()),
        "call_started names the system device open now: {:?}",
        started_lines[0]
    );
    assert_eq!(
        started_lines[0].get("mic"),
        Some(call_support::MIC_ID),
        "the mic is unchanged"
    );
    let meta = rig.only_meta();
    assert_eq!(
        meta_endpoint(&meta, "system"),
        json!(new_id),
        "meta.json names the system device open now: {meta}"
    );
    assert_eq!(meta_endpoint(&meta, "mic"), json!(call_support::MIC_ID));
    assert!(
        device_lines(&rig).is_empty(),
        "a reopen before the call is not a change of the call: {:?}",
        device_lines(&rig)
    );
    assert!(meta_changes(&rig).is_empty(), "{:?}", meta_changes(&rig));
}

#[test]
fn record_on_after_a_mic_reopen_under_subtitles_names_the_default_and_shows_mic_changed() {
    // T-248 Acceptance 2, 3: subtitles on, the selected mic is lost and reopened on the
    // default input while record is off (nothing shown, D6). Record on: `call_started mic=`
    // and `meta.json` name the reopened mic, and the indicator shows `MicChanged` once; no
    // `call_device` line or entry (the change is not the call's).
    // Bite: the old mic id kept; the MicChanged dropped when no call records (the mic's
    // warning raised only inside `Writer::outcome` with a call); the warning raised twice.
    let rig = CallRig::with_capacity(16_384, quiet_with_mic);
    subtitles_with_a_reopened_track(&rig, Track::Mic);
    assert_eq!(
        kind_count(&rig, WarningKind::MicChanged),
        0,
        "premise (D6): nothing is shown while record is off"
    );
    started(&rig, CallSource::Tray);
    let shown = wait(|| kind_count(&rig, WarningKind::MicChanged) == 1);
    let warnings = warnings_of(&rig);
    rig.source.feed(Track::System, 1_000, 1_400, 0.1);
    polled(&rig);
    let count = kind_count(&rig, WarningKind::MicChanged);
    rig.session.stop(StopReason::User);

    let new_id = reopened_id(Track::Mic, 2);
    let started_lines = rig.lines_named("call_started");
    assert_eq!(started_lines.len(), 1, "{:?}", rig.call_lines());
    assert_eq!(
        started_lines[0].get("mic"),
        Some(new_id.as_str()),
        "call_started names the mic open now: {:?}",
        started_lines[0]
    );
    let meta = rig.only_meta();
    assert_eq!(
        meta_endpoint(&meta, "mic"),
        json!(new_id),
        "meta.json names the mic open now: {meta}"
    );
    assert!(shown, "MicChanged is shown at record start: {warnings:?}");
    assert_eq!(count, 1, "once: {warnings:?}");
    assert!(device_lines(&rig).is_empty(), "{:?}", device_lines(&rig));
    assert!(meta_changes(&rig).is_empty(), "{:?}", meta_changes(&rig));
}

#[test]
fn every_later_call_on_the_same_captures_shows_a_mic_reopens_mic_changed_once() {
    // T-248 decisions #381 Q1 (a): the mic left the device the captures were opened on, so
    // every call on these captures shows `MicChanged`, once per call (the writer's flag is
    // never cleared while the captures live). Call 1 shows it, record off (subtitles kept),
    // call 2 shows it again, once, and names the reopened mic too.
    // Bite: the flag cleared after the first call (the second call shows none); the warning
    // pushed twice per call; the second call naming the first open's mic.
    let rig = CallRig::with_capacity(16_384, quiet_with_mic);
    subtitles_with_a_reopened_track(&rig, Track::Mic);
    started(&rig, CallSource::Tray);
    assert!(
        wait(|| kind_count(&rig, WarningKind::MicChanged) == 1),
        "the first call shows MicChanged for the reopen: {:?}",
        warnings_of(&rig)
    );
    assert_eq!(
        rig.session.toggle_record(false, CallSource::Tray),
        Toggled::Stopped
    );
    assert!(rig.session.is_subtitles(), "premise: subtitles go on");
    assert_eq!(
        kind_count(&rig, WarningKind::MicChanged),
        0,
        "premise: the first call's warnings end with it"
    );
    started(&rig, CallSource::Hotkey);
    let shown = wait(|| kind_count(&rig, WarningKind::MicChanged) == 1);
    let warnings = warnings_of(&rig);
    polled(&rig);
    let count = kind_count(&rig, WarningKind::MicChanged);
    rig.session.stop(StopReason::User);

    assert!(shown, "the second call shows it too: {warnings:?}");
    assert_eq!(count, 1, "once: {warnings:?}");
    let new_id = reopened_id(Track::Mic, 2);
    let started_lines = rig.lines_named("call_started");
    assert_eq!(started_lines.len(), 2, "{:?}", rig.call_lines());
    for line in &started_lines {
        assert_eq!(line.get("mic"), Some(new_id.as_str()), "{line:?}");
    }
}

#[test]
fn record_on_after_a_subtitles_open_fell_back_to_the_default_mic_shows_mic_changed() {
    // T-248 decisions #381 Q1 (a), the open-time seed: the selected mic is gone when the
    // subtitles open the captures, so the open falls back to the default input. Nothing is
    // shown while record is off (D6); the call that starts on these captures shows
    // `MicChanged` once, as it did before the writer owned the flag.
    // Bite: the writer's flag not seeded from the open's warnings.
    let rig = CallRig::with_capacity(16_384, quiet_with_mic);
    rig.source.fail_next(Track::Mic, OpenError::NoDevice);
    assert_eq!(
        rig.session.toggle_subtitles(true, CallSource::Switch),
        Toggled::Started
    );
    assert_eq!(
        kind_count(&rig, WarningKind::MicChanged),
        0,
        "premise (D6): nothing is shown while record is off"
    );
    started(&rig, CallSource::Tray);
    let shown = wait(|| kind_count(&rig, WarningKind::MicChanged) == 1);
    let warnings = warnings_of(&rig);
    polled(&rig);
    let count = kind_count(&rig, WarningKind::MicChanged);
    rig.session.stop(StopReason::User);
    assert!(shown, "MicChanged is shown at record start: {warnings:?}");
    assert_eq!(count, 1, "once: {warnings:?}");
}

#[test]
fn record_on_over_a_track_down_after_a_reopen_names_its_last_opened_endpoint() {
    // T-248 decisions #381 Q2 (a): the system track was reopened (second endpoint), then died
    // again and every open fails; declared silent under subtitles. Record on: the track is
    // down, `meta.json` names the endpoint it was last opened on (not the first one), and
    // T-222's change is kept: one `call_device cause=no_device to=none` line and one entry at
    // position 0.
    // Bite: the first open's id named for a down track; the id dropped or the placeholder of
    // a never-opened track; the T-222 entry lost or not at 0.
    let rig = CallRig::with_capacity(16_384, quiet);
    subtitles_with_a_reopened_track(&rig, Track::System);
    rig.source.feed(Track::Mic, 1_000, 1_500, 0.1);
    rig.source.set_stamp_ms(1_500);
    rig.source.fail_all(Track::System, OpenError::NoDevice);
    rig.source
        .lose(Track::System, LossCause::NotAvailable, 1_500);
    assert!(
        wait(|| rig.source.attempts(Track::System) >= 3),
        "premise: the first reopen attempt after the second loss comes at once"
    );
    advance(&rig, ms(2_000));
    polled(&rig);
    assert!(
        rig.call_lines().is_empty(),
        "premise (D6): nothing is logged under subtitles: {:?}",
        rig.call_lines()
    );
    started(&rig, CallSource::Tray);
    rig.source.feed(Track::Mic, 1_500, 4_000, 0.3);
    drained(&rig, &[Track::Mic], 4_000);
    assert!(
        wait(|| device_lines(&rig).len() == 1),
        "T-222's declaration is logged for the call: {:?}",
        rig.call_lines()
    );
    rig.session.stop(StopReason::User);

    let meta = rig.only_meta();
    assert_eq!(
        meta_endpoint(&meta, "system"),
        json!(reopened_id(Track::System, 2)),
        "a down track names its last-opened endpoint: {meta}"
    );
    let started_lines = rig.lines_named("call_started");
    assert_eq!(started_lines.len(), 1);
    assert_eq!(
        started_lines[0].get("system"),
        Some(reopened_id(Track::System, 2).as_str())
    );
    let lines = device_lines(&rig);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0].get("cause"), Some("no_device"));
    assert_eq!(lines[0].get("to"), Some("none"));
    let changes = meta_changes(&rig);
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0]["to"], Value::Null);
    assert_eq!(changes[0]["at_ms"], json!(0), "{changes:?}");
}

// ---- T-244: the progress closure of `drained` tracks the consumer's sample counts -------

/// The Mic refill feeds this many blocks (1 ms each in the consumer), then disarms itself.
const DRAIN_REFILL: usize = 3_000;

/// Subtitles on, a 300 Hz tone on the Mic for 400 ms, handled (the quiet rig, record off).
fn drain_rig() -> CallRig {
    let rig = CallRig::with(quiet);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    rig.source.feed_tone(Track::Mic, 0, 400, 0.5);
    drained(&rig, &[Track::Mic], 400);
    rig
}

#[test]
fn drained_passes_a_backlog_that_keeps_draining_past_its_budget() {
    // T-244 Acceptance 1 and 3: the Mic backlog keeps being consumed (the refill feeds one
    // 20 ms block per handled block, 1 ms each, 3 000 times: at least 3 s in total) for
    // longer than the 2 s stall budget, so `drained_within` returns only because its
    // progress closure sees the consumer's sample count grow. Bite: `count` replaced by a
    // constant (the wait panics "the writer stopped consuming" after 2 s). Limit: one
    // awaited track, so a count of `tracks[0]` or of a superset is not caught.
    let rig = drain_rig();
    let pause = rig.session.pause_writer();
    rig.source.feed_tone(Track::Mic, 400, 420, 0.5);
    rig.subtitles
        .arm_refill(Track::Mic, &rig.source, 420, DRAIN_REFILL);
    drop(pause);

    let budget = Duration::from_secs(2);
    let upto = 420 + 20 * DRAIN_REFILL as u64;
    let ((), took) = common::timing::measure(|| drained_within(&rig, &[Track::Mic], upto, budget));

    assert_eq!(
        rig.subtitles.refilled(),
        DRAIN_REFILL,
        "the whole refill was consumed"
    );
    // A lower bound, no ceiling (F-021): the drain outlasted the stall budget.
    common::timing::at_least(took, budget);
}

#[test]
fn drained_fails_with_its_message_when_the_consumer_stalls() {
    // T-244 Acceptance 2: the writer parks inside the Mic consumer before the sample count
    // grows, so the count stays at 400 ms worth for the whole budget; `drained_within`
    // fails with its message instead of hanging. Bite: the message without the phrase, a
    // budget ignored (the 20 s BUDGET used: the test runs long, the panic still comes).
    let rig = drain_rig();
    rig.subtitles.arm_park(Track::Mic);
    rig.source.feed_tone(Track::Mic, 400, 800, 0.5);

    let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        drained_within(&rig, &[Track::Mic], 800, ms(300))
    }));
    // Release first: a failed assertion below must not leave the writer parked.
    rig.subtitles.release_park();
    rig.session.stop(StopReason::User);

    let payload = out.expect_err("the stalled consumer makes drained_within panic");
    let message = payload
        .downcast_ref::<String>()
        .cloned()
        .expect("the panic carries a formatted String message");
    assert!(
        message.contains("the writer stopped consuming"),
        "the stall message: {message}"
    );
}

// ---- T-226: the two stop branches the writer faults reach -----------------------------------

#[test]
fn a_failed_final_page_write_at_stop_logs_call_storage_failed_kind_write() {
    // T-126 mutant 36 (`let _ = enc.finish();` in `CallSession::finish`): the encoder's
    // closing write fails, once (F-024). Subtitles and record on, 2.3 s fed and drained,
    // then the mic file's next write is armed and the call stops with less than one Ogg page
    // of new audio, so the stop's flush pushes without a page write and the fault lands in
    // `enc.finish()` (not in `Writer::apply`'s push, which would make it a `storage_error`
    // stop). Asserts exactly one `call_storage_failed kind=write`, the stop reason still
    // `user` and the meta written ready-to-transcribe. Bite: the error dropped at
    // `enc.finish()` in `CallSession::finish` (no line).
    let rig = CallRig::with_capacity(8_192, quiet);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    started(&rig, CallSource::Tray);
    let both = [Track::Mic, Track::System];
    rig.source.feed_both(0, 2_300, 0.3, 0.2);
    rig.source.set_stamp_ms(2_300);
    rig.mono.advance(ms(2_300));
    drained(&rig, &both, 2_300);
    assert!(
        rig.lines_named("call_storage_failed").is_empty(),
        "premise: nothing failed before the stop"
    );

    rig.opener.fail_next_write("mic.opus");
    assert!(rig.session.stop(StopReason::User));

    assert_eq!(
        storage_failed_kinds(&rig),
        vec!["write".to_string()],
        "the finish failure is logged once"
    );
    let meta = rig.only_meta();
    assert_eq!(meta["state"], json!("ready-to-transcribe"));
    assert_eq!(
        meta["stop_reason"],
        json!("user"),
        "the fault landed in the finish, not in a push: {meta}"
    );
    let stopped = rig.lines_named("call_stopped");
    assert_eq!(stopped.len(), 1);
    assert_eq!(stopped[0].get("reason"), Some("user"));
}

#[test]
fn a_writer_that_panicked_is_stopped_with_call_storage_failed_kind_write() {
    // T-126 mutant 54 (the `None` arm of `CallSession::finish` logs nothing): the writer
    // thread panics once, in the consumer's `audio` for the first mic block (before any lock
    // of the fake; record-only cannot reach it, the consumer is fed only under subtitles).
    // The stop gets no recording back: one `call_storage_failed kind=write`, the meta
    // written ready-to-transcribe with duration 0 and reason `user`, the indicator off.
    // Bite: the `None` arm of `finish` without its log line.
    let rig = CallRig::with_capacity(8_192, quiet);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    started(&rig, CallSource::Tray);
    rig.subtitles.arm_panic(Track::Mic);
    rig.source.feed(Track::Mic, 0, 20, 0.3);
    assert!(
        wait(|| !rig.subtitles.panic_pending()),
        "premise: the writer reached the armed `audio` call and panicked"
    );

    assert!(rig.session.stop(StopReason::User));

    assert_eq!(
        storage_failed_kinds(&rig),
        vec!["write".to_string()],
        "the lost writer is logged once"
    );
    let meta = rig.only_meta();
    assert_eq!(meta["state"], json!("ready-to-transcribe"));
    assert_eq!(meta["duration_ms"], json!(0));
    assert_eq!(meta["stop_reason"], json!("user"));
    assert_eq!(rig.lines_named("call_stopped").len(), 1);
    assert_eq!(rig.indicator.recording_flags().last(), Some(&false));
}

// ---- T-305: the subtitle feed carries times and breaks ------------------------------------
//
// Spec 008 contracts/core-subtitles.md "Feed": the writer hands `Started`, `Audio` with the
// block's capture stamp, `Break` and `Stopped` to the consumer; a loss, a drop, a refused
// block and a full feed channel each give a `Break` (with the end of the last block delivered
// for that track) before that track's next `Audio`; the track's resampler never carries
// samples across a break; the writer never waits for the consumer, so the recorded bytes do
// not depend on the feed. Rules: F-018 (waits poll state; a consumer that must not be read
// is held by `Unread`, whose watchdog frees a stuck writer after `BUDGET` so a red run
// ends), F-024 (the `Lost` and the drops are one event each, nothing fails repeatedly).

fn ats(events: &[Got]) -> Vec<CaptureStamp> {
    events
        .iter()
        .filter_map(|e| match e {
            Got::Audio { at, .. } => Some(*at),
            _ => None,
        })
        .collect()
}

fn stamps(from_ms: u64, to_ms: u64) -> Vec<CaptureStamp> {
    (from_ms..to_ms)
        .step_by(20)
        .map(CaptureStamp::from_ms)
        .collect()
}

/// The feed items the receiver holds right now.
fn drain_feed(rx: &FeedReceiver) -> Vec<FeedItem> {
    std::iter::from_fn(|| rx.try_recv()).collect()
}

fn feed_audio_ats(items: &[FeedItem]) -> Vec<CaptureStamp> {
    items
        .iter()
        .filter_map(|i| match i {
            FeedItem::Audio { at, .. } => Some(*at),
            _ => None,
        })
        .collect()
}

/// Both tracks have delivered `want` samples in total to the fake consumer.
fn both_have(rig: &CallRig, want: usize) -> bool {
    wait(|| {
        rig.subtitles.samples(Track::Mic) >= want && rig.subtitles.samples(Track::System) >= want
    })
}

#[test]
fn the_feed_is_started_then_audio_with_each_blocks_stamp_then_stopped_per_run() {
    // T-305 Acceptance 1 (order): subtitles on with record off, two runs of 400 ms on both
    // tracks. Every run is `Started`, then only `Audio`, then `Stopped` (the second `Stopped`
    // comes with the captures closing: the run ends with the writer); each track's `Audio`
    // carries the capture stamp of its block, non-decreasing; nothing breaks, nothing is
    // delivered between a `Stopped` and the next `Started`.
    // Bite: no `Started` at the spawn or at the toggle, no `Stopped` at the end of the run,
    // an `Audio` stamped 0 or with the wrong block's stamp, a `Break` with no discontinuity.
    let rig = CallRig::with_capacity(256, quiet);
    assert_eq!(
        rig.session.toggle_subtitles(true, CallSource::Switch),
        Toggled::Started
    );
    rig.source.feed_both(0, 400, 0.3, 0.1);
    assert!(both_have(&rig, fed(0, 400)), "premise: the first run flows");
    assert_eq!(
        rig.session.toggle_subtitles(false, CallSource::Switch),
        Toggled::Stopped
    );
    assert_eq!(
        rig.session.toggle_subtitles(true, CallSource::Switch),
        Toggled::Started
    );
    rig.source.feed_both(1_000, 1_200, 0.3, 0.1);
    assert!(
        both_have(&rig, fed(0, 400) + fed(1_000, 1_200)),
        "premise: the second run flows"
    );
    assert_eq!(
        rig.session.toggle_subtitles(false, CallSource::Switch),
        Toggled::Stopped
    );

    let events = rig.subtitles.events();
    // The runs: Started, items, Stopped, Started, items, Stopped, with nothing outside.
    let mut open = false;
    let mut runs = 0;
    for e in &events {
        match e {
            Got::Started => {
                assert!(!open, "a Started inside a run: {events:?}");
                open = true;
                runs += 1;
            }
            Got::Stopped => {
                assert!(open, "a Stopped outside a run: {events:?}");
                open = false;
            }
            Got::Audio { .. } => assert!(open, "audio outside a run: {events:?}"),
            Got::Break { .. } => panic!("no discontinuity, yet a break: {events:?}"),
        }
    }
    assert!(!open && runs == 2, "two closed runs: {events:?}");
    for track in [Track::Mic, Track::System] {
        let mut want = stamps(0, 400);
        want.extend(stamps(1_000, 1_200));
        let got = rig.subtitles.track_events(track);
        assert_eq!(ats(&got), want, "{track:?}: the stamps of the blocks");
        assert!(
            ats(&got).windows(2).all(|w| w[0] <= w[1]),
            "{track:?}: capture order"
        );
        assert!(
            got.iter().all(|e| matches!(e, Got::Audio { len: 320, .. })),
            "{track:?}: 16 kHz mono blocks: {got:?}"
        );
    }
}

#[test]
fn started_follows_a_subtitles_on_under_record_and_stopped_a_subtitles_off_under_record() {
    // T-305 Acceptance 1: subtitles toggled while a call records (the writer's command, the
    // captures stay open): `Started` comes with the on, `Stopped` with the off, and the audio
    // that goes on after the off is not fed (the recording still gets it).
    // Bite: no `Started` for `Command::Subtitles(true)`, no `Stopped` for
    // `Command::Subtitles(false)`, an `Audio` after the `Stopped`.
    let rig = CallRig::with_capacity(256, quiet);
    started(&rig, CallSource::Tray);
    rig.source.feed(Track::Mic, 0, 200, 0.3);
    assert!(
        rig.subtitles.events().is_empty(),
        "nothing is fed while subtitles are off: {:?}",
        rig.subtitles.events()
    );
    assert_eq!(
        rig.session.toggle_subtitles(true, CallSource::Switch),
        Toggled::Started
    );
    assert_eq!(rig.subtitles.events(), vec![Got::Started]);
    rig.source.feed(Track::Mic, 200, 400, 0.3);
    assert!(wait(|| rig.subtitles.samples(Track::Mic) == fed(200, 400)));
    assert_eq!(
        rig.session.toggle_subtitles(false, CallSource::Switch),
        Toggled::Stopped
    );
    let after_off = rig.subtitles.events();
    assert_eq!(after_off.last(), Some(&Got::Stopped), "{after_off:?}");
    assert_eq!(
        after_off.iter().filter(|e| **e == Got::Stopped).count(),
        1,
        "{after_off:?}"
    );
    rig.source.feed(Track::Mic, 400, 600, 0.3);
    assert!(rig.session.stop(StopReason::User));
    assert_eq!(
        rig.subtitles.events(),
        after_off,
        "nothing follows the Stopped"
    );
}

#[test]
fn a_loss_gives_a_break_with_the_end_of_the_last_block_before_the_next_audio() {
    // T-305 Acceptance 1 (Lost): ten Mic blocks (0..200 ms), the stream dies, the track
    // reopens, the next block is at 400 ms. The Mic events are ten `Audio`, one `Break` with
    // `at` = 200 ms (the end of the last block delivered), then the `Audio` at 400 ms. The
    // System track, which delivered nothing, gets no `Break`.
    // Bite: no `Break` at a `Lost`, a `Break` stamped with the loss time or the next block's
    // `at`, a `Break` after the next `Audio`, a `Break` for a track with nothing delivered.
    let rig = CallRig::with_capacity(256, quiet);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    rig.source.feed(Track::Mic, 0, 200, 0.3);
    rig.source.set_stamp_ms(200);
    rig.source.lose(Track::Mic, LossCause::NotAvailable, 300);
    assert!(
        wait(|| rig.source.ok_opens(Track::Mic) == 2),
        "premise: the track is reopened"
    );
    rig.source.feed(Track::Mic, 400, 460, 0.3);
    assert!(wait(
        || rig.subtitles.samples(Track::Mic) == fed(0, 200) + fed(400, 460)
    ));

    let got = rig.subtitles.track_events(Track::Mic);
    let brk = got
        .iter()
        .position(|e| matches!(e, Got::Break { .. }))
        .unwrap_or_else(|| panic!("a Lost gives a Break: {got:?}"));
    assert_eq!(
        got[brk],
        Got::Break {
            track: Track::Mic,
            at: CaptureStamp::from_ms(200)
        },
        "{got:?}"
    );
    assert_eq!(ats(&got[..brk]), stamps(0, 200), "{got:?}");
    assert_eq!(ats(&got[brk + 1..]), stamps(400, 460), "{got:?}");
    assert_eq!(
        got.iter().filter(|e| e.track().is_some()).count(),
        got.len()
    );
    assert_eq!(
        got.iter()
            .filter(|e| matches!(e, Got::Break { .. }))
            .count(),
        1,
        "{got:?}"
    );
    assert!(
        rig.subtitles.track_events(Track::System).is_empty(),
        "the System track delivered nothing and broke nothing"
    );
    rig.session.toggle_subtitles(false, CallSource::Switch);
}

/// Subtitles on, the writer held; 20 Mic blocks (0..400 ms) overflow a channel of 8 (12 are
/// dropped); the writer is released and handles the 8 queued ones. The channel is empty again
/// when this returns. Returns the rig with the writer running.
fn after_a_drop() -> CallRig {
    let rig = CallRig::with_capacity(8, quiet);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    let pause = rig.session.pause_writer();
    rig.source.feed(Track::Mic, 0, 400, 0.3);
    drop(pause);
    assert!(
        wait(|| rig.subtitles.calls() == 8),
        "premise: the 8 queued blocks are handled (the rest was dropped by the channel)"
    );
    rig
}

#[test]
fn a_drop_gives_a_break_with_the_end_of_the_last_block_delivered_before_the_next_audio() {
    // T-305 Acceptance 1 (Dropped; `TrackEvent::Dropped` has no time of its own): blocks
    // 0..160 ms are delivered, 160..400 ms dropped by the full track channel, the next
    // block is at 400 ms. The Mic events are 8 `Audio` (0..160 ms), one `Break` with
    // `at` = 160 ms, then the `Audio` at 400 ms.
    // Bite: no `Break` at a `Dropped`, a `Break` stamped with the dropped blocks' end or the
    // next block's `at`, a `Break` delivered after the next `Audio`.
    let rig = after_a_drop();
    rig.source.feed(Track::Mic, 400, 460, 0.3);
    assert!(wait(
        || rig.subtitles.samples(Track::Mic) == fed(0, 160) + fed(400, 460)
    ));
    let got = rig.subtitles.track_events(Track::Mic);
    let mut want: Vec<Got> = Vec::new();
    for at in stamps(0, 160) {
        want.push(Got::Audio {
            track: Track::Mic,
            at,
            len: 320,
            max: 0.3,
            min: 0.3,
        });
    }
    want.push(Got::Break {
        track: Track::Mic,
        at: CaptureStamp::from_ms(160),
    });
    for at in stamps(400, 460) {
        want.push(Got::Audio {
            track: Track::Mic,
            at,
            len: 320,
            max: 0.3,
            min: 0.3,
        });
    }
    assert_eq!(got, want);
    rig.session.toggle_subtitles(false, CallSource::Switch);
}

#[test]
fn a_refused_block_gives_a_break_with_the_end_of_the_last_block_delivered() {
    // T-305 Acceptance 1 (refused block: its audio is lost, so it is a discontinuity): five
    // blocks (0..100 ms), one stereo block with an odd sample count the feed cannot convert,
    // then a block at 120 ms. `Break` with `at` = 100 ms comes before the `Audio` at 120 ms;
    // the refused block itself delivers nothing.
    // Bite: a refused block with no `Break`, a `Break` stamped with the refused block's end.
    let rig = CallRig::with_capacity(256, quiet);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    rig.source.feed(Track::Mic, 0, 100, 0.3);
    rig.source.feed_ragged(Track::Mic, 100);
    rig.source.feed(Track::Mic, 120, 160, 0.3);
    assert!(wait(
        || rig.subtitles.samples(Track::Mic) == fed(0, 100) + fed(120, 160)
    ));
    let got = rig.subtitles.track_events(Track::Mic);
    let brk = got
        .iter()
        .position(|e| matches!(e, Got::Break { .. }))
        .unwrap_or_else(|| panic!("a refused block gives a Break: {got:?}"));
    assert_eq!(
        got[brk],
        Got::Break {
            track: Track::Mic,
            at: CaptureStamp::from_ms(100)
        },
        "{got:?}"
    );
    assert_eq!(ats(&got[..brk]), stamps(0, 100), "{got:?}");
    assert_eq!(ats(&got[brk + 1..]), stamps(120, 160), "{got:?}");
    rig.session.toggle_subtitles(false, CallSource::Switch);
}

/// FR-007: what comes out after a `Break` holds none of what went in before it. `before` is
/// the +0.5 DC fed ahead of the break, the later input is -0.5 DC: a resampler that keeps its
/// filter tail and its held input puts positive samples after the break.
#[track_caller]
fn assert_nothing_crosses_the_break(got: &[Got]) {
    let brk = got
        .iter()
        .position(|e| matches!(e, Got::Break { .. }))
        .unwrap_or_else(|| panic!("a Break stands between the two inputs: {got:?}"));
    assert!(
        got[..brk]
            .iter()
            .any(|e| matches!(e, Got::Audio { max, .. } if *max > 0.3)),
        "premise: the +0.5 input came out before the break: {got:?}"
    );
    let after: Vec<&Got> = got[brk + 1..].iter().collect();
    assert!(
        !after.is_empty(),
        "premise: audio follows the break: {got:?}"
    );
    for e in &after {
        let Got::Audio { max, .. } = e else {
            panic!("only audio follows the break: {got:?}");
        };
        assert!(
            *max < 0.2,
            "a sample of the input before the break came out after it (max {max}): {got:?}"
        );
    }
    assert!(
        matches!(after.last(), Some(Got::Audio { min, .. }) if *min < -0.3),
        "premise: the -0.5 input settles after the break: {got:?}"
    );
}

#[test]
fn at_48_khz_no_sample_from_before_a_drop_comes_out_after_it() {
    // T-305 Acceptance 2 (FR-007): a 48 kHz stereo source of +0.5 DC, blocks dropped by the
    // full channel, then -0.5 DC. The feed's resampler holds input and a filter tail across
    // blocks; at a drop it is reset, so the first sample after the `Break` is the new input's.
    // Bite: the `SubtitleFeed` not reset at a `Dropped` (the tail of the +0.5 comes out after
    // the break), a `Break` with no reset.
    let rig = CallRig::with_capacity(8, quiet);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    let pause = rig.session.pause_writer();
    rig.source.feed_format(Track::Mic, 48_000, 2, 0, 400, 0.5);
    drop(pause);
    assert!(
        wait(|| rig.subtitles.calls() == 8),
        "premise: the 8 queued blocks are handled"
    );
    rig.source
        .feed_format(Track::Mic, 48_000, 2, 400, 500, -0.5);
    assert!(
        wait(|| ats(&rig.subtitles.track_events(Track::Mic)).contains(&CaptureStamp::from_ms(480))),
        "premise: the new input is delivered"
    );
    assert_nothing_crosses_the_break(&rig.subtitles.track_events(Track::Mic));
    rig.session.toggle_subtitles(false, CallSource::Switch);
}

#[test]
fn at_48_khz_no_sample_from_before_a_loss_comes_out_after_it() {
    // T-305 Acceptance 2 (FR-007) for a `Lost`: +0.5 DC at 48 kHz stereo, the stream dies,
    // the track reopens, then -0.5 DC. Bite: the feed not reset at a `Lost`.
    let rig = CallRig::with_capacity(256, quiet);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    rig.source.feed_format(Track::Mic, 48_000, 2, 0, 400, 0.5);
    rig.source.set_stamp_ms(400);
    rig.source.lose(Track::Mic, LossCause::NotAvailable, 400);
    assert!(
        wait(|| rig.source.ok_opens(Track::Mic) == 2),
        "premise: the track is reopened"
    );
    rig.source
        .feed_format(Track::Mic, 48_000, 2, 500, 600, -0.5);
    assert!(
        wait(|| ats(&rig.subtitles.track_events(Track::Mic)).contains(&CaptureStamp::from_ms(580))),
        "premise: the new input is delivered"
    );
    assert_nothing_crosses_the_break(&rig.subtitles.track_events(Track::Mic));
    rig.session.toggle_subtitles(false, CallSource::Switch);
}

#[test]
fn a_full_feed_channel_gives_a_break_with_the_end_of_the_last_block_it_delivered() {
    // T-305 Acceptance 1 (full channel): the feed channel holds 4 items and nobody reads it
    // while 20 Mic blocks go by; the writer handles all of them. The receiver then finds
    // `Started` and the first blocks only (the rest was dropped, never queued late); once it
    // has made room, the next block comes with a `Break` whose `at` is the end of the last
    // block it did get, ahead of that `Audio`.
    // Bite: a full channel that drops silently (no `Break`), a `Break` stamped with the
    // dropped blocks' end or the next block's `at`, a `Break` after the next `Audio`, a
    // pending `Break` lost when the receiver makes room.
    let (tx, rx) = feed_channel(4);
    let counting = Counting::new(Arc::new(tx));
    let rig = CallRig::with_consumer(256, quiet, counting.clone());
    let unread = Unread::hold(rx);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    rig.source.feed(Track::Mic, 0, 400, 0.3);
    assert!(
        wait(|| counting.audio(Track::Mic) == 20),
        "the writer handled all 20 blocks while nobody read the channel"
    );
    let rx = unread.released().expect("the writer was never stuck");

    let first = drain_feed(&rx);
    assert_eq!(first.first(), Some(&FeedItem::Started), "{first:?}");
    let delivered = feed_audio_ats(&first);
    assert!(
        (1..=4).contains(&delivered.len()),
        "a channel of 4 holds at most 4 blocks: {first:?}"
    );
    assert_eq!(
        delivered,
        stamps(0, 20 * delivered.len() as u64),
        "{first:?}"
    );
    assert!(
        first.iter().all(|i| !matches!(i, FeedItem::Break { .. })),
        "the break waits for room: {first:?}"
    );

    rig.source.feed(Track::Mic, 400, 440, 0.3);
    let mut later: Vec<FeedItem> = Vec::new();
    assert!(
        wait(|| {
            later.extend(drain_feed(&rx));
            later.len() >= 3
        }),
        "the break and the next blocks arrive: {later:?}"
    );
    let end = CaptureStamp::from_ms(20 * delivered.len() as u64);
    assert_eq!(
        later[0],
        FeedItem::Break {
            track: Track::Mic,
            at: end
        },
        "{later:?}"
    );
    assert_eq!(feed_audio_ats(&later), stamps(400, 440), "{later:?}");
    assert!(matches!(later[1], FeedItem::Audio { .. }), "{later:?}");
    rig.session.toggle_subtitles(false, CallSource::Switch);
}

#[test]
fn a_break_met_by_a_full_feed_channel_is_still_owed_before_the_next_audio() {
    // T-305 Acceptance 1 (full channel, the writer's own `Break`): the channel of 4 takes
    // exactly 4 blocks and is full (nothing was dropped yet, so no break is owed); then the
    // track is lost and the writer's `Break` finds no room. The receiver makes room and the
    // next block must come after that `Break`, stamped with the end of the 4th block.
    // Bite: a `Break` the full channel refuses and forgets (no pending `Break`).
    let (tx, rx) = feed_channel(4);
    let counting = Counting::new(Arc::new(tx));
    let rig = CallRig::with_consumer(256, quiet, counting.clone());
    let unread = Unread::hold(rx);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    rig.source.feed(Track::Mic, 0, 80, 0.3);
    assert!(
        wait(|| counting.audio(Track::Mic) == 4),
        "premise: the four blocks reached the feed"
    );
    rig.source.set_stamp_ms(80);
    rig.source.lose(Track::Mic, LossCause::NotAvailable, 80);
    assert!(
        wait(|| rig.source.ok_opens(Track::Mic) == 2),
        "premise: the track is reopened, the loss was handled"
    );
    let rx = unread.released().expect("the writer was never stuck");
    let first = drain_feed(&rx);
    assert_eq!(first.first(), Some(&FeedItem::Started), "{first:?}");
    assert_eq!(feed_audio_ats(&first), stamps(0, 80), "{first:?}");
    assert!(
        first.iter().all(|i| !matches!(i, FeedItem::Break { .. })),
        "premise: the full channel took no break: {first:?}"
    );

    rig.source.feed(Track::Mic, 500, 540, 0.3);
    let mut later: Vec<FeedItem> = Vec::new();
    assert!(
        wait(|| {
            later.extend(drain_feed(&rx));
            later.len() >= 3
        }),
        "the break and the next blocks arrive: {later:?}"
    );
    assert_eq!(
        later[0],
        FeedItem::Break {
            track: Track::Mic,
            at: CaptureStamp::from_ms(80)
        },
        "{later:?}"
    );
    assert_eq!(feed_audio_ats(&later), stamps(500, 540), "{later:?}");
    rig.session.toggle_subtitles(false, CallSource::Switch);
}

#[test]
fn stopped_arrives_although_the_feed_channel_is_full_and_nothing_follows_it() {
    // T-305 Acceptance 1 (`Stopped` with a full channel): a feed channel of 2 that nobody
    // reads, 20 Mic blocks, then subtitles off. `Started` and `Stopped` do not travel through
    // the bounded channel, so the receiver finds `Started` first and `Stopped` last, once
    // each, with only the first blocks (in capture order) between them.
    // Bite: `Started` or `Stopped` sent through the bounded channel (lost when it is full),
    // a `Stopped` that is never sent at the run's end, audio of the run after the `Stopped`.
    let (tx, rx) = feed_channel(2);
    let counting = Counting::new(Arc::new(tx));
    let rig = CallRig::with_consumer(256, quiet, counting.clone());
    let unread = Unread::hold(rx);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    rig.source.feed(Track::Mic, 0, 400, 0.3);
    assert!(
        wait(|| counting.audio(Track::Mic) == 20),
        "the writer handled all 20 blocks while nobody read the channel"
    );
    assert_eq!(
        rig.session.toggle_subtitles(false, CallSource::Switch),
        Toggled::Stopped
    );
    assert!(wait(|| counting.stopped() == 1), "the writer sent Stopped");
    let rx = unread.released().expect("the writer was never stuck");
    let items = drain_feed(&rx);
    assert_eq!(items.first(), Some(&FeedItem::Started), "{items:?}");
    assert_eq!(items.last(), Some(&FeedItem::Stopped), "{items:?}");
    assert_eq!(
        items.iter().filter(|i| **i == FeedItem::Started).count(),
        1,
        "{items:?}"
    );
    assert_eq!(
        items.iter().filter(|i| **i == FeedItem::Stopped).count(),
        1,
        "{items:?}"
    );
    let got = feed_audio_ats(&items);
    assert_eq!(got, stamps(0, 20 * got.len() as u64), "{items:?}");
    assert!(
        items[1..items.len() - 1]
            .iter()
            .all(|i| matches!(i, FeedItem::Audio { .. } | FeedItem::Break { .. })),
        "{items:?}"
    );
}

#[test]
fn stopped_is_delivered_while_one_tracks_channel_never_empties() {
    // T-305 Acceptance 1 (`Stopped` under a track channel that never empties; T-273's rig):
    // subtitles off (the writer's command) while the Mic channel is refilled by every handle.
    // The command is answered, and the consumer's last event is its one `Stopped`: the run
    // ended even though the writer never saw an empty channel.
    // Bite: `Stopped` sent only when a drain finds the channel empty or at the writer's end
    // (the record-on writer is still running), no `Stopped` for `Command::Subtitles(false)`.
    let rig = overload_rig(true);
    let (toggled, _, _) = under_overload(&rig, |s| s.toggle_subtitles(false, CallSource::Switch));
    rig.subtitles.disarm_refill();
    assert_eq!(toggled, Toggled::Stopped);
    let events = rig.subtitles.events();
    assert_eq!(events.last(), Some(&Got::Stopped), "the run's end");
    assert_eq!(
        events.iter().filter(|e| **e == Got::Stopped).count(),
        1,
        "once"
    );
    assert_eq!(events.first(), Some(&Got::Started));
    assert!(rig.session.stop(StopReason::User));
}

#[test]
fn a_receiver_that_never_reads_does_not_delay_the_writer_or_the_recording() {
    // T-305 Acceptance 3, the failure branch: record and subtitles on, the feed channel of 2
    // is never read, and 2 s of tone go by on both tracks. The writer handles every block
    // (the consumer's counts reach 100 per track within the usual progress budget, not
    // after the channel is read), the stop returns, and the stored tracks hold the whole
    // tone: a writer parked in a blocking send would stop at the third block.
    // Bite: `send` instead of `try_send` behind the port (the counts stop at the capacity,
    // `Unread` frees the writer after `BUDGET` and the receiver is gone: `released` is
    // `None`), a consumer called with a lock the writer waits on.
    let (tx, rx) = feed_channel(2);
    let counting = Counting::new(Arc::new(tx));
    let rig = CallRig::with_consumer(256, quiet, counting.clone());
    let unread = Unread::hold(rx);
    rig.session.toggle_subtitles(true, CallSource::Switch);
    started(&rig, CallSource::Tray);
    rig.source.feed_tone(Track::Mic, 0, 2_000, 0.5);
    rig.source.feed_tone(Track::System, 0, 2_000, 0.5);
    let ok = common::timing::eventually_progressing(
        BUDGET,
        || counting.audio(Track::Mic) + counting.audio(Track::System),
        || counting.audio(Track::Mic) == 100 && counting.audio(Track::System) == 100,
    );
    assert!(
        ok,
        "the writer stopped handling blocks behind a receiver nobody reads: mic {}, system {}",
        counting.audio(Track::Mic),
        counting.audio(Track::System)
    );
    assert!(rig.session.stop(StopReason::User));
    for file in ["mic.opus", "system.opus"] {
        let samples = track_samples(&rig, file);
        assert!(
            samples.len() >= 1_900 * 16,
            "{file} holds the whole tone: {} samples",
            samples.len()
        );
    }
    assert!(
        unread.released().is_some(),
        "the writer never waited for the receiver"
    );
    rig.session.toggle_subtitles(false, CallSource::Switch);
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum FeedMode {
    /// Record only.
    Off,
    /// Subtitles on before the record starts, and for all of it.
    On,
    /// Subtitles on after the first second, off after the second.
    Toggled,
    /// Subtitles on with a feed channel of 1 that nobody reads.
    Stuck,
}

/// One call of 3 s of tone on both tracks, the same blocks in every mode; the bytes of
/// `mic.opus` and `system.opus` as stored.
fn recorded_with(mode: FeedMode) -> [Vec<u8>; 2] {
    let (rig, held) = if mode == FeedMode::Stuck {
        let (tx, rx) = feed_channel(1);
        let consumer = Counting::new(Arc::new(tx));
        (
            CallRig::with_consumer(16_384, quiet, consumer),
            Some(Unread::hold(rx)),
        )
    } else {
        (CallRig::with_capacity(16_384, quiet), None)
    };
    if matches!(mode, FeedMode::On | FeedMode::Stuck) {
        assert_eq!(
            rig.session.toggle_subtitles(true, CallSource::Switch),
            Toggled::Started
        );
    }
    started(&rig, CallSource::Tray);
    let both = |from, to| {
        rig.source.feed_tone(Track::Mic, from, to, 0.5);
        rig.source.feed_tone(Track::System, from, to, 0.3);
    };
    both(0, 1_000);
    if mode == FeedMode::Toggled {
        assert_eq!(
            rig.session.toggle_subtitles(true, CallSource::Switch),
            Toggled::Started
        );
    }
    both(1_000, 2_000);
    if mode == FeedMode::Toggled {
        assert_eq!(
            rig.session.toggle_subtitles(false, CallSource::Switch),
            Toggled::Stopped
        );
    }
    both(2_000, 3_000);
    assert!(rig.session.stop(StopReason::User), "{mode:?}");
    if let Some(held) = held {
        assert!(
            held.released().is_some(),
            "{mode:?}: the writer was stuck behind the receiver"
        );
    }
    let dir = rig.folders().first().cloned().expect("a call folder");
    ["mic.opus", "system.opus"].map(|file| std::fs::read(dir.join(file)).expect(file))
}

#[test]
fn the_recorded_tracks_are_byte_identical_with_the_feed_off_on_toggled_and_stuck() {
    // T-305 Acceptance 4 (FR-012, contract: "A recording's bytes are the same with Subtitles
    // on, off, or toggled during the call"): four calls fed the same 3 s of tone, record only;
    // subtitles on throughout; on for the second second only; on throughout behind a
    // feed channel nobody reads. The two tracks' files are the same bytes in all four (a
    // fifth call, record only again, shows the recording itself is deterministic).
    // Bite: a feed that changes what the writer stores (a block consumed from the shared
    // buffer, a reset of the timeline at a toggle), a stuck receiver that parks the writer
    // (the stop never finishes its drain: `Unread` frees it and the mode fails).
    let off = recorded_with(FeedMode::Off);
    assert!(
        off.iter().all(|bytes| bytes.len() > 1_000),
        "premise: the tracks hold audio"
    );
    assert_eq!(
        recorded_with(FeedMode::Off),
        off,
        "premise: the same blocks give the same bytes"
    );
    for mode in [FeedMode::On, FeedMode::Toggled, FeedMode::Stuck] {
        let got = recorded_with(mode);
        assert!(
            got[0] == off[0],
            "{mode:?}: mic.opus differs from record only"
        );
        assert!(
            got[1] == off[1],
            "{mode:?}: system.opus differs from record only"
        );
    }
}
