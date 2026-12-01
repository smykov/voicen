//! T-150: the shell's Windows audio-device notifications and communications check
//! (`voicen_lib::win::audio_notify`, spec 007 R4, FR-010, FR-012; T070/T071; invariants N1-N4 of
//! docs/tasks/T-150.md). Windows CI only (decision #5): `IMMDeviceEnumerator` exists only there.
//!
//! API pinned for the developer (docs/tasks/T-150.md `## Tests`; the module does not exist yet,
//! so this file fails to compile until it does; that unresolved import is the red):
//!
//! ```text
//! voicen_lib::win::audio_notify::
//!   NotifyFactory                         // unit struct, Send + Sync; implements core's
//!                                         // `DeviceEventsFactory` (open() boxes `AudioNotify::open()`)
//!   AudioNotify                           // implements core's `DeviceEvents`
//!     ::open() -> AudioNotify             // N3: COM guard (MTA, RPC_E_CHANGED_MODE tolerated),
//!                                         // enumerator, client, RegisterEndpointNotificationCallback,
//!                                         // all on the calling thread; any failure -> an AudioNotify
//!                                         // with registered() == false whose next() is always None
//!     ::detached() -> (IMMNotificationClient, AudioNotify)
//!                                         // test seam: the same client type `open()` registers,
//!                                         // wired to the returned receiver, registered NOWHERE
//!                                         // (no COM guard, no enumerator); registered() == false;
//!                                         // dropping the AudioNotify drops the receiver only
//!     ::registered(&self) -> bool         // true only after a successful registration
//!     DeviceEvents::next(&self) -> Option<DeviceEvent>   // non-blocking pull (mpsc try_recv)
//!   ComCheck                              // unit struct, Send + Sync; implements core's
//!                                         // `CommunicationsCheck` (N4)
//!   differs_of(comms: Result<String, i32>, console: Result<String, i32>) -> Result<bool, i32>
//!                                         // pure: both Ok -> Ok(comms != console); comms Err(c)
//!                                         // -> Err(c) (also when console is Err); console Err(c)
//!                                         // with comms Ok -> Err(c)
//! ```
//!
//! Added by T-227 (the step seams that give T-150 mutants 06, 08-11 and 13 a test; the
//! implement stage builds them, this file fails to compile until it does):
//!
//! ```text
//! voicen_lib::win::audio_notify::
//!   run_bounded(budget: Duration, lookup: impl FnOnce() -> Result<bool, i32> + Send + 'static)
//!     -> Result<bool, i32>                // `ComCheck::differs` is `run_bounded(OPEN_BUDGET, check)`:
//!                                         // the lookup's answer; no answer within `budget` ->
//!                                         // Err(ERROR_TIMEOUT); the lookup ended without an answer
//!                                         // (a panic) or no helper thread -> Err(E_UNEXPECTED)
//!   check_with<G, E>(init: impl FnOnce() -> Result<G, i32>,
//!                    create: impl FnOnce() -> Result<E, i32>,
//!                    id: impl Fn(&E, ERole) -> Result<String, i32>) -> Result<bool, i32>
//!                                         // the check's steps in order: `init` (COM; G is kept
//!                                         // alive to the end), `create` (the enumerator), `id`
//!                                         // for eCommunications then eConsole, `differs_of`; a
//!                                         // failed step is that step's Err (init: any Err), the
//!                                         // later steps do not run
//!   id_text(got: windows::core::Result<PWSTR>) -> Result<String, i32>
//!                                         // the `GetId` step: Err(e) -> Err(os_code(e)); a null
//!                                         // pointer -> Err(E_UNEXPECTED); else the text, the
//!                                         // CoTaskMemAlloc'd string freed with CoTaskMemFree
//!   AudioNotify::open_probed() -> (AudioNotify, std::sync::Weak<()>)
//!                                         // `open()` plus a lifetime token: the NotifyClient holds
//!                                         // the Arc<()>, so the Weak upgrades while the client
//!                                         // lives (the registration holds it) and not after Drop
//!   release_registration<R>(registration: Option<R>, unregister: impl FnOnce(&R))
//!                                         // Some(r): `unregister(&r)` exactly once, then `r` is
//!                                         // dropped (unregister before release); None: nothing,
//!                                         // `unregister` is never called. `AudioNotify::drop` is
//!                                         // `release_registration(self.registration.take(), |r|
//!                                         // { let _ = unsafe { r.enumerator.Unregister...(&r.client) }; })`,
//!                                         // COM uninitialised last
//! ```
//!
//! The client's N1 table (every callback posts at most one event and returns `S_OK`):
//!
//! ```text
//! OnDefaultDeviceChanged(eRender,  eConsole, _) -> DefaultOutputChanged
//! OnDefaultDeviceChanged(eCapture, eConsole, _) -> DefaultInputChanged
//! OnDefaultDeviceChanged(any other flow or role, out-of-range values included) -> none
//! OnDeviceRemoved(id)                           -> DeviceRemoved(id)
//! OnDeviceStateChanged(id, DEVICE_STATE_ACTIVE) -> none
//! OnDeviceStateChanged(id, DISABLED | NOTPRESENT | UNPLUGGED) -> DeviceRemoved(id)
//! OnDeviceAdded, OnPropertyValueChanged         -> none
//! ```
//!
//! The runner has no render or capture endpoint (run 46413447214 @ 3c71ffc7,
//! docs/decisions/windows-ci-runner.md › Open). The two OS-facing tests still accept both answers and print
//! the fact (read it with `-- --nocapture`; it goes into windows-ci-runner.md). Real device
//! switches, per-role callback order and Bluetooth are the owner's manual check (quickstart 3).
//!
//! No verdict is a ceiling on a measured time (T-201): a call that could hang runs under
//! `timing_support::within_hang`, the "no event" window is `holds_for`.
#![cfg(windows)]

mod timing_support;

use std::cell::Cell;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use cpal::traits::HostTrait;
use timing_support::{holds_for, within_hang, HANG};
use voicen_core::call::{CommunicationsCheck, DeviceEvent, DeviceEvents, DeviceEventsFactory};
use voicen_core::platform::DeviceId;
use voicen_lib::win::audio_notify::{
    check_with, differs_of, id_text, release_registration, run_bounded, AudioNotify, ComCheck,
    NotifyFactory,
};
use windows::core::{Error, GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    ERROR_NOT_FOUND, ERROR_TIMEOUT, E_FAIL, E_UNEXPECTED, PROPERTYKEY,
};
use windows::Win32::Media::Audio::{
    eAll, eCapture, eCommunications, eConsole, eMultimedia, eRender, EDataFlow, ERole,
    DEVICE_STATE, DEVICE_STATE_ACTIVE, DEVICE_STATE_DISABLED, DEVICE_STATE_NOTPRESENT,
    DEVICE_STATE_UNPLUGGED,
};
use windows::Win32::System::Com::CoTaskMemAlloc;

/// A fake endpoint id (the real ones look like `{0.0.0.00000000}.{GUID}`), once with a non-ASCII
/// character so the UTF-16 to `String` step is exercised.
const IDS: [&str; 2] = [
    "{0.0.1.00000000}.{11111111-2222-3333-4444-555555555555}",
    "{0.0.0.00000000}.{aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee}-\u{fc}",
];

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Every event pending now (the pull is non-blocking: the callback posted before it returned).
fn drain(notify: &AudioNotify) -> Vec<DeviceEvent> {
    let mut out = Vec::new();
    while let Some(event) = notify.next() {
        out.push(event);
        assert!(out.len() < 100, "next() never runs dry");
    }
    out
}

fn removed(id: &str) -> DeviceEvent {
    DeviceEvent::DeviceRemoved(DeviceId(id.to_string()))
}

// ---- 1. register and unregister on one thread, no event on the runner (Acceptance 2) ------

#[test]
fn register_and_unregister_on_the_device_thread_with_no_event_on_the_runner() {
    // Acceptance 2 (T070, T071; N3): on a spawned thread (core's device thread) `open()`
    // registers, nothing arrives from a runner where no device changes, and the drop on the
    // same thread unregisters and returns (an unregister waits for a running callback, so a
    // hang here is a callback that blocked; `within_hang` reports it). The factory path (what
    // core calls) gives the same no-event stream. A runner whose Audio services refuse the
    // registration is the printed `registered() == false` branch: then the assertion on
    // `registered()` is red for a runner reason and the orchestrator decides (T-150 approach).
    // Bite: a registration that never happens (registered() false), an event posted on
    // registration (a synthetic DefaultOutputChanged), a Drop that unregisters on another
    // thread or not at all (the drop hangs or the callback outlives its sender), a COM guard
    // dropped before the unregister.
    let Some(((registered, quiet, factory_quiet), _)) = within_hang(|| {
        let thread_id = thread::current().id();
        let notify = AudioNotify::open();
        let registered = notify.registered();
        let quiet = holds_for(Duration::from_millis(300), || notify.next().is_none());
        drop(notify);
        assert_eq!(thread::current().id(), thread_id);

        let boxed: Box<dyn DeviceEvents> = NotifyFactory.open();
        let factory_quiet = holds_for(Duration::from_millis(100), || boxed.next().is_none());
        drop(boxed);
        (registered, quiet, factory_quiet)
    }) else {
        panic!("open / next / drop did not return within {HANG:?}");
    };
    timing_support::report(&format!(
        "T-150 fact: IMMNotificationClient registration on the runner: registered() = {registered}; \
         no event in 300 ms = {quiet}; no event through the factory in 100 ms = {factory_quiet}"
    ));
    assert!(
        registered,
        "the registration did not succeed on this runner"
    );
    assert!(quiet, "an event arrived on a runner with no device change");
    assert!(factory_quiet, "an event arrived through the factory");
}

// ---- 2. the callback map (Acceptance 4) ----------------------------------------------------

#[test]
fn every_callback_maps_to_at_most_one_typed_event() {
    // Acceptance 4 (T071; N1, N2): the client the module registers is called through its COM
    // interface for every flow x role (the named ones plus an out-of-range value of each) and
    // the four DEVICE_STATE values; `next()` yields exactly the N1 table, each callback
    // returns success at once and posts at most one event; after the receiving side is gone a
    // callback still returns success (send error ignored: no panic across the FFI boundary).
    // Bite: eCommunications or eMultimedia mapped to DefaultOutputChanged / DefaultInputChanged
    // (role rows), flow swapped (render <-> capture rows), DEVICE_STATE_ACTIVE mapped to
    // DeviceRemoved or a non-active state mapped to none (state rows), OnDeviceAdded or
    // OnPropertyValueChanged posting (none rows), two events from one callback (the `drain`
    // length), a `send(..).unwrap()` (the after-drop rows panic), a callback that returns an
    // error HRESULT, an id not carried through (DeviceRemoved payload).
    let (client, notify) = AudioNotify::detached();
    let mut wrong = Vec::new();

    let flows = [eRender, eCapture, eAll, EDataFlow(3)];
    let roles = [eConsole, eMultimedia, eCommunications, ERole(3)];
    for id in IDS {
        let w = wide(id);
        let pw = PCWSTR(w.as_ptr());
        for flow in flows {
            for role in roles {
                // SAFETY: `pw` points into `w`, NUL-terminated and alive for the call.
                let got = unsafe { client.OnDefaultDeviceChanged(flow, role, pw) };
                let want: Vec<DeviceEvent> = if flow == eRender && role == eConsole {
                    vec![DeviceEvent::DefaultOutputChanged]
                } else if flow == eCapture && role == eConsole {
                    vec![DeviceEvent::DefaultInputChanged]
                } else {
                    Vec::new()
                };
                let events = drain(&notify);
                if got.is_err() || events != want {
                    wrong.push(format!(
                        "OnDefaultDeviceChanged({flow:?}, {role:?}): {got:?}, events {events:?}, \
                         expected Ok and {want:?}"
                    ));
                }
            }
        }

        // SAFETY: as above.
        let got = unsafe { client.OnDeviceRemoved(pw) };
        let events = drain(&notify);
        if got.is_err() || events != vec![removed(id)] {
            wrong.push(format!(
                "OnDeviceRemoved({id}): {got:?}, events {events:?}, expected Ok and [{:?}]",
                removed(id)
            ));
        }

        let states: [(DEVICE_STATE, bool); 4] = [
            (DEVICE_STATE_ACTIVE, false),
            (DEVICE_STATE_DISABLED, true),
            (DEVICE_STATE_NOTPRESENT, true),
            (DEVICE_STATE_UNPLUGGED, true),
        ];
        for (state, gone) in states {
            // SAFETY: as above.
            let got = unsafe { client.OnDeviceStateChanged(pw, state) };
            let want = if gone { vec![removed(id)] } else { Vec::new() };
            let events = drain(&notify);
            if got.is_err() || events != want {
                wrong.push(format!(
                    "OnDeviceStateChanged({id}, {state:?}): {got:?}, events {events:?}, \
                     expected Ok and {want:?}"
                ));
            }
        }

        // SAFETY: as above.
        let got = unsafe { client.OnDeviceAdded(pw) };
        let events = drain(&notify);
        if got.is_err() || !events.is_empty() {
            wrong.push(format!("OnDeviceAdded({id}): {got:?}, events {events:?}"));
        }
        let key = PROPERTYKEY {
            fmtid: GUID::zeroed(),
            pid: 0,
        };
        // SAFETY: as above; `key` is passed by value.
        let got = unsafe { client.OnPropertyValueChanged(pw, key) };
        let events = drain(&notify);
        if got.is_err() || !events.is_empty() {
            wrong.push(format!(
                "OnPropertyValueChanged({id}): {got:?}, events {events:?}"
            ));
        }
    }

    // The receiving side gone (the stream dropped while the registration is still live): every
    // callback must still return success and must not panic.
    drop(notify);
    let w = wide(IDS[0]);
    let pw = PCWSTR(w.as_ptr());
    // SAFETY: as above.
    unsafe {
        let results = [
            (
                "OnDefaultDeviceChanged",
                client.OnDefaultDeviceChanged(eRender, eConsole, pw),
            ),
            ("OnDeviceRemoved", client.OnDeviceRemoved(pw)),
            (
                "OnDeviceStateChanged",
                client.OnDeviceStateChanged(pw, DEVICE_STATE_UNPLUGGED),
            ),
        ];
        for (name, got) in results {
            if got.is_err() {
                wrong.push(format!("{name} after the receiver was dropped: {got:?}"));
            }
        }
    }

    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

// ---- 3. the communications check on the runner (Acceptance 3, the failure branch) ----------

#[test]
fn the_communications_check_returns_a_value_or_none_without_error() {
    // Acceptance 3 (T070; N4), the failure branch: on a runner with no render endpoint the
    // check answers `Err(code)` (core: none), with endpoints `Ok(bool)`; either way it returns
    // (no panic, no hang: `within_hang` reports one), and an `Err` carries a real, non-zero OS
    // code. The branch taken is printed. Bite: an `unwrap` / `expect` on GetDefaultAudioEndpoint
    // (the panic fails the test on a device-less runner), an `Err(0)` for a failed call, a
    // check that blocks on a device activation. A lookup error swallowed at its origin
    // (`GetDefaultAudioEndpoint` failing turned into an empty id, so `Ok(false)`) is caught by
    // the oracle below on a runner without a render endpoint: cpal's own lookup of the eConsole
    // render default (`GetDefaultAudioEndpoint(eRender, eConsole)`, the same call the check
    // makes) finds none, so the check must answer `Err`. With a render endpoint that branch is
    // not reached; a lost error in `differs_of` is pinned by the decision table below.
    let Some((answer, _)) = within_hang(|| ComCheck.differs()) else {
        panic!("the communications check did not return within {HANG:?}");
    };
    let Some((has_render_default, _)) =
        within_hang(|| cpal::default_host().default_output_device().is_some())
    else {
        panic!("cpal's default output lookup did not return within {HANG:?}");
    };
    timing_support::report(&format!(
        "T-150 fact: eConsole render default present (cpal) = {has_render_default}"
    ));
    if !has_render_default {
        assert!(
            answer.is_err(),
            "no eConsole render default on this runner, yet the check answered {answer:?}: \
             a failed lookup was turned into a verdict"
        );
    }
    match answer {
        Ok(differs) => {
            timing_support::report(&format!("T-150 fact: communications check: Ok({differs}) (the runner has a render endpoint)"));
        }
        Err(code) => {
            assert_ne!(code, 0, "a failed check carries no OS code");
            timing_support::report(&format!(
                "T-150 fact: communications check: Err({code} = {code:#x}) (core: none)"
            ));
        }
    }
}

// ---- 4. the decision table (Acceptance 3) --------------------------------------------------

#[test]
fn the_communications_decision_table() {
    // Acceptance 3 (N4): the pure decision over the two device ids: same -> Ok(false),
    // different -> Ok(true), the communications lookup failing with ERROR_NOT_FOUND (1168) ->
    // Err(1168), the console lookup failing -> Err, both failing -> the communications code.
    // No error is turned into a verdict (core treats Err as none, but the shell reports it).
    // Bite: `Ok(false)` on any Err (the swallowed error), `Ok(true)` on an Err, the two ids
    // compared by length or prefix, the equal case inverted, the console code reported when
    // both fail.
    let a = || Ok::<String, i32>(IDS[0].to_string());
    let b = || Ok::<String, i32>(IDS[1].to_string());
    assert_eq!(differs_of(a(), a()), Ok(false), "same device");
    assert_eq!(differs_of(a(), b()), Ok(true), "different devices");
    assert_eq!(differs_of(b(), a()), Ok(true), "different devices, swapped");
    assert_eq!(
        differs_of(Err(1168), a()),
        Err(1168),
        "no communications device"
    );
    assert_eq!(differs_of(a(), Err(5)), Err(5), "no console device");
    assert_eq!(
        differs_of(Err(1168), Err(5)),
        Err(1168),
        "both lookups failed"
    );
    assert_eq!(
        differs_of(Err(-2_147_023_728), Err(-2_147_024_891)),
        Err(-2_147_023_728),
        "an HRESULT code passes through unchanged"
    );
}

// ---- 5. the bounded runner (T-227; T-150 mutants 10 and 11) ---------------------------------

/// A budget for `run_bounded` to give up on; it is an input, not a measured verdict.
const BUDGET: Duration = Duration::from_millis(100);

#[test]
fn the_bounded_runner_answers_with_the_lookup_and_fails_on_a_timeout_or_a_lost_helper() {
    // T-150 Acceptance 3 failure branch (T-227): `run_bounded(budget, lookup)` is the lookup's
    // own answer; a lookup that does not answer within the budget is `Err(ERROR_TIMEOUT)`; a
    // lookup that ends without an answer (it panics) is `Err(E_UNEXPECTED)`; never an `Ok`
    // verdict for a check that did not finish. The blocked lookup is released only after the
    // runner returned (a channel, no sleep), so the answer cannot come from the lookup.
    // Bite: the timeout arm answering Ok(false) (mutant 10) or another code, the disconnected
    // arm answering Ok(false) (mutant 11) or another code, the lookup's Err swallowed, the
    // lookup's Ok(true) turned into Ok(false).
    let Some((rows, _)) = within_hang(|| {
        let ok_true = run_bounded(BUDGET, || Ok(true));
        let ok_false = run_bounded(BUDGET, || Ok(false));
        let err = run_bounded(BUDGET, || Err(1168));

        let (release, wait) = mpsc::channel::<()>();
        let timed_out = run_bounded(BUDGET, move || {
            let _ = wait.recv();
            Ok(false)
        });
        drop(release);

        let panicked = run_bounded(BUDGET, || -> Result<bool, i32> {
            panic!("a lookup that ends without an answer (the T-227 test's planted panic)")
        });
        (ok_true, ok_false, err, timed_out, panicked)
    }) else {
        panic!("run_bounded did not return within {HANG:?}");
    };
    let (ok_true, ok_false, err, timed_out, panicked) = rows;
    assert_eq!(ok_true, Ok(true), "the lookup's Ok(true)");
    assert_eq!(ok_false, Ok(false), "the lookup's Ok(false)");
    assert_eq!(err, Err(1168), "the lookup's Err passes through");
    assert_eq!(
        timed_out,
        Err(ERROR_TIMEOUT.0 as i32),
        "a lookup past the budget"
    );
    assert_eq!(
        panicked,
        Err(E_UNEXPECTED.0),
        "a lookup that ended without an answer"
    );
}

// ---- 6. the check's steps, one failing at a time (T-227; T-150 mutants 06, 08, 09) ----------

#[test]
fn each_step_of_the_check_that_fails_alone_makes_the_check_fail() {
    // T-150 Acceptance 3 failure branch (T-227): `check_with(init, create, id)` with exactly one
    // step failing and the others succeeding is that step's `Err`, not a verdict, and the steps
    // after it do not run. Bite: COM init failing turned into Ok(false) (mutant 09), the
    // enumerator's creation failing turned into Ok(false) (mutant 06), either role's id
    // failing turned into an empty id or Ok (the id rows), the steps run out of order, an
    // `Err` swallowed in `differs_of`.
    let same = |_: &(), _: windows::Win32::Media::Audio::ERole| Ok("{id-a}".to_string());

    // init fails alone: Err, and `create` and `id` never run.
    let created = Cell::new(false);
    let asked = Cell::new(0);
    let got = check_with(
        || Err::<(), i32>(E_FAIL.0),
        || {
            created.set(true);
            Ok(())
        },
        |_: &(), _| {
            asked.set(asked.get() + 1);
            Ok("{id-a}".to_string())
        },
    );
    assert!(got.is_err(), "init failed alone: {got:?}");
    assert!(!created.get(), "create ran after init failed");
    assert_eq!(asked.get(), 0, "an id lookup ran after init failed");

    // create fails alone: exactly its code, `id` never runs.
    let asked = Cell::new(0);
    let got = check_with(
        || Ok(()),
        || Err::<(), i32>(1168),
        |_: &(), _| {
            asked.set(asked.get() + 1);
            Ok("{id-a}".to_string())
        },
    );
    assert_eq!(got, Err(1168), "create failed alone");
    assert_eq!(asked.get(), 0, "an id lookup ran after create failed");

    // the communications id fails alone, then the console id fails alone.
    for failing in [eCommunications, eConsole] {
        let got = check_with(
            || Ok(()),
            || Ok(()),
            |_: &(), role| {
                if role == failing {
                    Err(5)
                } else {
                    Ok("{id-a}".to_string())
                }
            },
        );
        assert_eq!(got, Err(5), "the {failing:?} id failed alone");
    }

    // all steps succeed: the verdict is the comparison of the two ids, for either role order.
    assert_eq!(check_with(|| Ok(()), || Ok(()), same), Ok(false), "same id");
    let got = check_with(
        || Ok(()),
        || Ok(()),
        |_: &(), role| {
            Ok(if role == eCommunications {
                "{id-a}".to_string()
            } else {
                "{id-b}".to_string()
            })
        },
    );
    assert_eq!(got, Ok(true), "different ids");
}

#[test]
fn the_get_id_step_is_an_error_for_a_failed_call_or_a_null_id_and_the_text_otherwise() {
    // T-150 Acceptance 3 failure branch (T-227): `id_text` over `IMMDevice::GetId`'s result: a
    // failed call is `Err(its OS code)` (a Win32 error by its Win32 code, any other HRESULT
    // as is), a null id is `Err(E_UNEXPECTED)`, a real id is its text (non-ASCII kept).
    // Bite: the failed call turned into an empty id or Ok (mutant 08), the code lost (Err(0)),
    // a null id read as text (a crash) or as an empty id, the text cut or not converted.
    assert_eq!(
        id_text(Err(Error::from(ERROR_NOT_FOUND.to_hresult()))),
        Err(1168),
        "a Win32 error keeps its Win32 code"
    );
    assert_eq!(
        id_text(Err(Error::from(E_FAIL))),
        Err(E_FAIL.0),
        "another HRESULT as is"
    );
    assert_eq!(id_text(Ok(PWSTR::null())), Err(E_UNEXPECTED.0), "a null id");
    for text in IDS {
        let w = wide(text);
        // SAFETY: the block is `w.len()` u16 long, filled by the copy before it is read; ownership
        // passes to `id_text`, which frees it with CoTaskMemFree exactly once.
        let id = unsafe {
            let raw = CoTaskMemAlloc(w.len() * 2).cast::<u16>();
            assert!(!raw.is_null(), "CoTaskMemAlloc");
            std::ptr::copy_nonoverlapping(w.as_ptr(), raw, w.len());
            PWSTR(raw)
        };
        assert_eq!(id_text(Ok(id)), Ok(text.to_string()), "the id text");
    }
}

// ---- 7. the client's lifetime (T-227; T-150 mutant 13) --------------------------------------

#[test]
fn releasing_a_registration_unregisters_it_once_before_releasing_it() {
    // T-150 mutant 13, the deterministic guard (T-227 fallback seam): `release_registration`
    // with `Some(r)` calls the unregister step exactly once, on `r` still alive, and only then
    // drops `r`; the shared log reads exactly ["unregister", "release"]. With `None` nothing
    // runs. Bite: skipping the unregister call (mutant 13) leaves ["release"]; a call that
    // runs the step twice or after the release (a `Registration` released before the step, as
    // the in-step assert sees) leaves another log; a `None` that calls the step logs it.
    use std::cell::RefCell;
    use std::rc::Rc;

    struct Registration {
        log: Rc<RefCell<Vec<&'static str>>>,
    }
    impl Drop for Registration {
        fn drop(&mut self) {
            self.log.borrow_mut().push("release");
        }
    }

    let log = Rc::new(RefCell::new(Vec::new()));
    let step_log = Rc::clone(&log);
    release_registration(
        Some(Registration {
            log: Rc::clone(&log),
        }),
        move |r: &Registration| {
            // the registration is still alive here: its release has not been logged yet
            assert!(
                step_log.borrow().is_empty(),
                "the registration was released before it was unregistered"
            );
            r.log.borrow_mut().push("unregister");
        },
    );
    assert_eq!(
        *log.borrow(),
        vec!["unregister", "release"],
        "unregister exactly once, then release"
    );

    let none_log = Rc::new(RefCell::new(Vec::new()));
    let none_step_log = Rc::clone(&none_log);
    release_registration(None::<Registration>, move |_: &Registration| {
        none_step_log.borrow_mut().push("unregister");
    });
    assert!(
        none_log.borrow().is_empty(),
        "no registration: nothing is unregistered or released"
    );
}

#[test]
fn dropping_the_stream_unregisters_the_client_so_it_does_not_outlive_the_stream() {
    // T-150 N3 (T-227): the registered client is held by the enumerator's registration until
    // `Drop` unregisters it; the lifetime token the client carries (`open_probed`) upgrades
    // while the stream lives and is gone after the drop, on the thread that opened it. A hang
    // is a callback that blocked the unregister (`within_hang`). As the first test of this
    // file, a runner whose Audio services refuse the registration is red for a runner reason
    // (`registered()`), the printed fact. This is the real-COM check: the client does not
    // outlive the stream (a client kept alive by something else is red). Mutant 13's
    // deterministic guard is `releasing_a_registration_unregisters_it_once_before_releasing_it`;
    // whether mutant 13 also turns this one red is a hypothesis (COM may release the client
    // when the enumerator's last reference drops), a fact the next Windows CI run shows.
    let Some(((registered, alive, gone), _)) = within_hang(|| {
        let (notify, probe) = AudioNotify::open_probed();
        let registered = notify.registered();
        let alive = probe.upgrade().is_some();
        drop(notify);
        let gone = probe.upgrade().is_none();
        (registered, alive, gone)
    }) else {
        panic!("open_probed / drop did not return within {HANG:?}");
    };
    timing_support::report(&format!(
        "T-227 fact: client lifetime probe: registered() = {registered}; token alive while open = \
         {alive}; token gone after drop = {gone}"
    ));
    assert!(
        registered,
        "the registration did not succeed on this runner"
    );
    assert!(alive, "the client's token is gone while the stream is open");
    assert!(
        gone,
        "the client outlived the dropped stream: it was not unregistered"
    );
}
