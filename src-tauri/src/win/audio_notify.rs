//! The call mode's audio-device signals (spec 007 R4, FR-010, FR-012; T-150, invariants
//! N1-N4 of docs/tasks/T-150.md): [`NotifyFactory`] / [`AudioNotify`], core's
//! `DeviceEventsFactory` / `DeviceEvents` over an `IMMNotificationClient`, and [`ComCheck`],
//! core's `CommunicationsCheck` over `IMMDeviceEnumerator::GetDefaultAudioEndpoint`.
//!
//! The shell decides nothing about devices (N1): each callback maps through the pure
//! [`event_of`] onto at most one `DeviceEvent` and only posts it to the stream's channel
//! (an unbounded `mpsc` send, its error ignored); whether an id concerns a track is core's
//! route. A callback never blocks, takes no lock, never (un)registers or releases the
//! enumerator and never unwinds across the FFI boundary (N2): `UnregisterEndpointNotificationCallback`
//! waits for a running callback, so a callback that waited on the device thread would
//! deadlock its drop.
//!
//! One thread (N3): [`AudioNotify::open`] initialises COM (MTA; `RPC_E_CHANGED_MODE`
//! tolerated, no `CoUninitialize` then), creates the enumerator and registers the client on
//! the calling thread, which is core's device thread; `Drop` unregisters on the same thread
//! and releases the enumerator, in that order through [`release_registration`], then
//! uninitialises COM. A failed step leaves a stream with
//! `registered() == false` whose `next()` is always `None` and that holds nothing to
//! unregister (the stream-level loss map in `track_capture` still reports a lost track).
//! The client carries a lifetime token ([`AudioNotify::open_probed`]) so a test sees that
//! it does not outlive the dropped stream.
//!
//! The communications check (N4) runs on a helper thread bounded by [`OPEN_BUDGET`]
//! ([`run_bounded`]; it is called under the session lock); its steps run in order through
//! [`check_with`] (COM, the enumerator, each role's id, the `GetId` step being [`id_text`]),
//! a failed step being that step's `Err`; it compares the endpoint ids of the eCommunications and
//! eConsole render defaults through the pure [`differs_of`], opens or activates no device
//! and keeps no COM object past the call. `Err` carries only the OS code (`os_code`: the
//! audio "not found" is `HRESULT_FROM_WIN32(ERROR_NOT_FOUND)`, Win32 1168, not the
//! `E_NOTFOUND` constant of the windows crate's HtmlHelp module). Nothing here logs; ids
//! never leave the core ports.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Weak};
use std::thread;
use std::time::Duration;

use voicen_core::call::{CommunicationsCheck, DeviceEvent, DeviceEvents, DeviceEventsFactory};
use voicen_core::platform::DeviceId;
use windows::core::{implement, Result as WinResult, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_TIMEOUT, E_UNEXPECTED, PROPERTYKEY};
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eConsole, eRender, EDataFlow, ERole, IMMDeviceEnumerator,
    IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator, DEVICE_STATE,
    DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};

use super::capture::OPEN_BUDGET;
use super::{os_code, ComGuard};

/// Core's [`DeviceEventsFactory`]: each `open` is one [`AudioNotify::open`] on the calling
/// (device) thread.
pub struct NotifyFactory;

impl DeviceEventsFactory for NotifyFactory {
    fn open(&self) -> Box<dyn DeviceEvents> {
        Box::new(AudioNotify::open())
    }
}

/// One capture lifetime's device-event stream (core's [`DeviceEvents`]).
pub struct AudioNotify {
    /// The live registration; `None` when it failed or for a detached client.
    registration: Option<Registration>,
    receiver: Receiver<DeviceEvent>,
    /// Dropped last (field order and `Drop` below): after the unregister and the
    /// enumerator's release.
    _com: Option<ComGuard>,
}

struct Registration {
    enumerator: IMMDeviceEnumerator,
    client: IMMNotificationClient,
}

// SAFETY: the COM objects and the COM guard are created by `open` and released by `Drop` on
// the same thread: core creates the stream on its device thread, polls it there and drops it
// there (`DeviceEvents` docs, N3); between the two it is only moved, never used from another
// thread. `next` touches only the `Receiver`, which is `Send`.
unsafe impl Send for AudioNotify {}

impl AudioNotify {
    /// Registers a notification client on the calling thread (N3). Any failure (COM init,
    /// the enumerator, the registration) yields a stream with `registered() == false`
    /// whose `next()` is always `None`.
    pub fn open() -> AudioNotify {
        AudioNotify::open_probed().0
    }

    /// Test seam: [`AudioNotify::open`] plus a lifetime token of the client it registers.
    /// The client holds the token's `Arc`, so the `Weak` upgrades while the client lives
    /// (the registration holds a reference to it) and not after `Drop` unregistered and
    /// released it. With no client created (COM init failed) the `Weak` never upgrades.
    pub fn open_probed() -> (AudioNotify, Weak<()>) {
        let (sender, receiver) = mpsc::channel();
        let Ok(com) = ComGuard::init() else {
            let notify = AudioNotify {
                registration: None,
                receiver,
                _com: None,
            };
            return (notify, Weak::new());
        };
        let alive = Arc::new(());
        let probe = Arc::downgrade(&alive);
        let client: IMMNotificationClient = NotifyClient {
            sender,
            _alive: alive,
        }
        .into();
        // SAFETY: COM is initialised on this thread (`com`, alive until after the
        // unregister); the CLSID and the interface type match.
        let enumerator: WinResult<IMMDeviceEnumerator> =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) };
        let registration = enumerator.ok().and_then(|enumerator| {
            // SAFETY: `client` is a valid IMMNotificationClient that the registration holds
            // a reference to until it is unregistered in `Drop`, on this thread.
            unsafe { enumerator.RegisterEndpointNotificationCallback(&client) }
                .ok()
                .map(|()| Registration { enumerator, client })
        });
        let notify = AudioNotify {
            registration,
            receiver,
            _com: Some(com),
        };
        (notify, probe)
    }

    /// Test seam: the client type `open` registers, wired to the returned stream and
    /// registered nowhere (no COM guard, no enumerator; `registered() == false`).
    pub fn detached() -> (IMMNotificationClient, AudioNotify) {
        let (sender, receiver) = mpsc::channel();
        let client: IMMNotificationClient = NotifyClient {
            sender,
            _alive: Arc::new(()),
        }
        .into();
        let notify = AudioNotify {
            registration: None,
            receiver,
            _com: None,
        };
        (client, notify)
    }

    /// True only after a successful `RegisterEndpointNotificationCallback`.
    pub fn registered(&self) -> bool {
        self.registration.is_some()
    }
}

impl DeviceEvents for AudioNotify {
    fn next(&self) -> Option<DeviceEvent> {
        self.receiver.try_recv().ok()
    }
}

impl Drop for AudioNotify {
    fn drop(&mut self) {
        release_registration(self.registration.take(), |r| {
            // SAFETY: the same thread and COM apartment that registered (N3); synchronous:
            // returns after a running callback, which never waits on this thread (N2).
            let _ = unsafe {
                r.enumerator
                    .UnregisterEndpointNotificationCallback(&r.client)
            };
        });
        // `_com` drops after this body: COM is uninitialised last.
    }
}

/// The release order of a registration (N3): with `Some`, `unregister` runs exactly once on
/// the still-live registration, then the registration is dropped (unregister before
/// release); with `None`, nothing runs. [`AudioNotify`]'s `Drop` passes its registration and
/// the `UnregisterEndpointNotificationCallback` call.
pub fn release_registration<R>(registration: Option<R>, unregister: impl FnOnce(&R)) {
    if let Some(registration) = registration {
        unregister(&registration);
        drop(registration);
    }
}

/// One `IMMNotificationClient` callback, reduced to what [`event_of`] decides on.
enum Notice {
    DefaultChanged(EDataFlow, ERole),
    Removed(String),
    StateChanged(String, DEVICE_STATE),
    Ignored,
}

/// The N1 table: the eConsole default of render / capture changed -> `DefaultOutputChanged`
/// / `DefaultInputChanged`; a removed device, or one whose new state is not
/// `DEVICE_STATE_ACTIVE` -> `DeviceRemoved(id)`; everything else -> none.
fn event_of(notice: Notice) -> Option<DeviceEvent> {
    match notice {
        Notice::DefaultChanged(flow, role) if role == eConsole && flow == eRender => {
            Some(DeviceEvent::DefaultOutputChanged)
        }
        Notice::DefaultChanged(flow, role) if role == eConsole && flow == eCapture => {
            Some(DeviceEvent::DefaultInputChanged)
        }
        Notice::DefaultChanged(..) | Notice::Ignored => None,
        Notice::Removed(id) => Some(DeviceEvent::DeviceRemoved(DeviceId(id))),
        Notice::StateChanged(_, state) if state == DEVICE_STATE_ACTIVE => None,
        Notice::StateChanged(id, _) => Some(DeviceEvent::DeviceRemoved(DeviceId(id))),
    }
}

/// The registered client: holds only the stream's `Sender` (N1, N2) and its lifetime token
/// (the `Arc` behind [`AudioNotify::open_probed`]'s `Weak`; never read).
#[implement(IMMNotificationClient)]
struct NotifyClient {
    sender: Sender<DeviceEvent>,
    _alive: Arc<()>,
}

impl NotifyClient {
    /// Maps and posts; never blocks (unbounded channel), ignores a gone receiver and
    /// never lets a panic unwind into COM. Always success.
    fn post(&self, notice: impl FnOnce() -> Notice) -> WinResult<()> {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            if let Some(event) = event_of(notice()) {
                let _ = self.sender.send(event);
            }
        }));
        Ok(())
    }
}

/// The endpoint id a callback passes (a null pointer -> empty; invalid UTF-16 replaced).
fn id_of(id: &PCWSTR) -> String {
    if id.is_null() {
        return String::new();
    }
    // SAFETY: a non-null id from COM (or the caller) is a NUL-terminated UTF-16 string,
    // valid for the duration of the callback.
    String::from_utf16_lossy(unsafe { id.as_wide() })
}

impl IMMNotificationClient_Impl for NotifyClient_Impl {
    fn OnDeviceStateChanged(
        &self,
        pwstrdeviceid: &PCWSTR,
        dwnewstate: DEVICE_STATE,
    ) -> WinResult<()> {
        self.post(|| Notice::StateChanged(id_of(pwstrdeviceid), dwnewstate))
    }

    fn OnDeviceAdded(&self, _pwstrdeviceid: &PCWSTR) -> WinResult<()> {
        self.post(|| Notice::Ignored)
    }

    fn OnDeviceRemoved(&self, pwstrdeviceid: &PCWSTR) -> WinResult<()> {
        self.post(|| Notice::Removed(id_of(pwstrdeviceid)))
    }

    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        _pwstrdefaultdeviceid: &PCWSTR,
    ) -> WinResult<()> {
        self.post(|| Notice::DefaultChanged(flow, role))
    }

    fn OnPropertyValueChanged(&self, _pwstrdeviceid: &PCWSTR, _key: &PROPERTYKEY) -> WinResult<()> {
        self.post(|| Notice::Ignored)
    }
}

/// Core's [`CommunicationsCheck`] (N4).
pub struct ComCheck;

impl CommunicationsCheck for ComCheck {
    /// The real check under [`run_bounded`] with [`OPEN_BUDGET`].
    fn differs(&self) -> Result<bool, i32> {
        run_bounded(OPEN_BUDGET, check)
    }
}

/// Runs `lookup` on a helper thread and waits at most `budget` for its answer: the answer
/// as is; none within `budget` -> `Err(ERROR_TIMEOUT)`; a helper that could not start or
/// ended without an answer (a panic) -> `Err(E_UNEXPECTED)`. A late answer is dropped with
/// the helper.
pub fn run_bounded(
    budget: Duration,
    lookup: impl FnOnce() -> Result<bool, i32> + Send + 'static,
) -> Result<bool, i32> {
    let (answer, result) = mpsc::channel();
    let spawned = thread::Builder::new()
        .name("comms-check".into())
        .spawn(move || {
            let _ = answer.send(lookup());
        });
    if spawned.is_err() {
        return Err(E_UNEXPECTED.0);
    }
    match result.recv_timeout(budget) {
        Ok(outcome) => outcome,
        Err(RecvTimeoutError::Timeout) => Err(ERROR_TIMEOUT.0 as i32),
        Err(RecvTimeoutError::Disconnected) => Err(E_UNEXPECTED.0),
    }
}

/// The check on the helper thread: COM, the enumerator, the two render defaults' ids, through
/// [`check_with`].
fn check() -> Result<bool, i32> {
    check_with(
        || ComGuard::init().map_err(|_| E_UNEXPECTED.0),
        || {
            // SAFETY: COM is initialised on this thread for the whole call (`check_with`
            // keeps the guard alive to its end); the CLSID and the interface type match.
            let enumerator: WinResult<IMMDeviceEnumerator> =
                unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) };
            enumerator.map_err(|err| os_code(&err))
        },
        default_id,
    )
}

/// The check's steps in order: `init` (its guard is kept alive to the end), `create` (the
/// enumerator), `id` for eCommunications then eConsole, then [`differs_of`]. A failed `init`
/// or `create` is its `Err` and no later step runs; the enumerator is dropped before the
/// guard.
pub fn check_with<G, E>(
    init: impl FnOnce() -> Result<G, i32>,
    create: impl FnOnce() -> Result<E, i32>,
    id: impl Fn(&E, ERole) -> Result<String, i32>,
) -> Result<bool, i32> {
    let _guard = init()?;
    let enumerator = create()?;
    let comms = id(&enumerator, eCommunications);
    let console = id(&enumerator, eConsole);
    drop(enumerator);
    differs_of(comms, console)
}

/// The endpoint id of the render default for `role`; no device is opened or activated.
fn default_id(enumerator: &IMMDeviceEnumerator, role: ERole) -> Result<String, i32> {
    // SAFETY: a live enumerator on a COM-initialised thread.
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, role) }
        .map_err(|err| os_code(&err))?;
    // SAFETY: as above; the returned string is ours to free with CoTaskMemFree.
    id_text(unsafe { device.GetId() })
}

/// The `GetId` step: `Err(e)` -> `Err(os_code(e))`; a null id -> `Err(E_UNEXPECTED)`; else
/// its text (invalid UTF-16 replaced). The id is `CoTaskMemAlloc`'d memory owned by the
/// caller of `GetId`; `id_text` takes that ownership and frees it with `CoTaskMemFree`
/// exactly once, after the copy.
pub fn id_text(got: WinResult<PWSTR>) -> Result<String, i32> {
    let id = got.map_err(|err| os_code(&err))?;
    if id.is_null() {
        return Err(E_UNEXPECTED.0);
    }
    // SAFETY: a non-null id from GetId is NUL-terminated UTF-16; freed exactly once, after
    // the copy.
    let text = String::from_utf16_lossy(unsafe { id.as_wide() });
    unsafe { CoTaskMemFree(Some(id.0 as *const core::ffi::c_void)) };
    Ok(text)
}

/// The N4 decision: both ids known -> whether they differ; the communications lookup failed
/// -> its code (also when the console lookup failed too); only the console one -> its code.
pub fn differs_of(comms: Result<String, i32>, console: Result<String, i32>) -> Result<bool, i32> {
    let comms = comms?;
    let console = console?;
    Ok(comms != console)
}
