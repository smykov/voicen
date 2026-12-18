//! T-142: the Calls window and its commands (spec 007 FR-033, FR-034, FR-036; contracts/ipc.md;
//! research R18; decisions #5, #45, #57, #273, #277, #279) over the shell's app wiring
//! (`build_app`, mock runtime) with the call part started by `voicen_lib::call::start_calls` over
//! fakes. Windows CI only (decision #5): none of this runs on the Linux dev host, so the red and
//! green evidence is the `ci.yml` run on `wip/T-142`.
//!
//! The invariants (docs/tasks/T-142.md analysis): (I2) at most one `calls` window, made on its own
//! opener thread, never waited for by the caller, and an open with `{root, id}` reaches the page as
//! exactly one `calls://open`, also on a window just created (no event before the page's
//! listeners exist); (I3) every command resolves `{root, id}` through core's guard, a bad root or
//! id is `notFound` with no port touched; (I4) copy writes exactly `CallStore::export_bytes(Md)`
//! through the one `Clipboard` port (`WinClipboard::set_text_excluded_from_history`); (I5) export
//! gets its target only from the `SaveDialog` port, a cancel is `{saved: false}` and writes
//! nothing, a pick writes only through `export_to`; (I6) a start and every stop emit one
//! `calls://changed {root, id}` to the `calls` label only, and (T-291) so does a final pass:
//! one when it starts, after its `transcribing` write, one when it ends. The ACL cases (I1)
//! are in `app_acl.rs`.
//!
//! Signatures this file assumes (the developer's target; none exists yet, so the file fails to
//! compile until they do, and that unresolved import is the red):
//!
//! ```text
//! voicen_lib::call::
//!   CallRef { pub root: String, pub id: String }
//!   open_calls(app: &AppHandle<R>, target: Option<CallRef>)  // posts to the `calls` opener thread, returns at once
//!   trait SaveDialog: Send + Sync
//!       { fn pick(&self, suggested_name: &str, format: voicen_core::call::storage::Format)
//!             -> io::Result<Option<PathBuf>> }               // Ok(None) = cancelled
//!   CallPorts { .., clipboard: Arc<dyn Clipboard>, folder: Arc<dyn FolderOpener>, save: Arc<dyn SaveDialog> }
//! label `calls`, page `/calls`; commands calls_list / calls_get / calls_copy_markdown /
//! calls_export / calls_open_folder (args `{root, id[, format]}`); events `calls://open` and
//! `calls://changed`, payload `{root, id}`; `calls_opened` keeps counting every `open_calls`.
//! The cold-window open (the developer's mechanism, T-142 analysis): the target is held and
//! emitted once, after the window's first `calls_list` (the page sends it only after its
//! listeners exist); on a window that already listed, it is emitted at once.
//! ```
//!
//! Subscribe before the action and match on `{root, id}`, never on "the first event" (F-018);
//! every wait is on state through `call_shell_support` / `timing_support` (F-031).
#![cfg(windows)]

mod call_shell_support;
mod loopback_support;
mod pass_mock_support;
mod timing_support;
mod win32_support;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;

use call_shell_support::{
    eventually, holds_for_a_while, plain_opener, CallRig, FakeFolder, FakeSave, PUMP_MS,
};
use pass_mock_support::{save_api_at, Mock};
use serde_json::{json, Value};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::menu::{MenuEvent, MenuId};
use tauri::test::{get_ipc_response, MockRuntime};
use tauri::webview::InvokeRequest;
use tauri::{Listener, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use voicen_core::call::final_pass::{PassQueue, QueuePosition};
use voicen_core::call::storage::{wire_root, Format};
use voicen_core::call::transcript::TranscriptV1;
use voicen_core::call::{CallSource, CallStore};
use voicen_core::platform::{Clipboard, FakeClipboard};
use voicen_core::secrets::FakeCredentialStore; // gitleaks:allow
use voicen_core::settings::gate::SettingsTab;
use voicen_core::test_support::local_models::FakeDisk;
use voicen_core::test_support::TempDir;
use voicen_core::tray::TrayAction;
use voicen_lib::call::{self, CallRef, CallRequest};
use voicen_lib::settings_window;
use voicen_lib::tray;
use voicen_lib::win::clipboard::WinClipboard;
use win32_support::{put_text, read_clipboard, serial, ClipboardState};

const WIRE_FIXTURE: &str = include_str!("../../e2e/fixtures/calls-wire.json");
const LABEL: &str = "calls";
const CHANGED: &str = "calls://changed";
const OPEN: &str = "calls://open";
const READY_ID: &str = "2026-10-29_100000";
const DAMAGED_ID: &str = "2026-10-26_081507-2";

/// `transcript.json` of the fixture's ready call (the text of core's storage tests).
const TRANSCRIPT_TEXT: &str = concat!(
    r#"{"schema":1,"call_id":"2026-10-29_100000","title":"Own title","#,
    r#""started_at":"2026-10-29T10:00:00+03:00","duration_ms":3600000,"#,
    r#""speakers":[{"id":"me","name":"X"},{"id":"s1","name":"Y"}],"#,
    r#""segments":[{"start_ms":0,"end_ms":2000,"track":"mic","speaker":"me","lang":"en","text":"Hello there","source":"final"},"#,
    r#"{"start_ms":1500,"end_ms":4000,"track":"system","speaker":"s1","lang":null,"text":"Hi","source":"final"}],"#,
    r#""engines":{"transcription":"api:whisper-1","diarization":null}}"#
);

// ---- helpers ------------------------------------------------------------------------------

fn fixture() -> Value {
    serde_json::from_str(WIRE_FIXTURE).expect("calls-wire.json is JSON")
}

fn menu_item(action: TrayAction) -> MenuEvent {
    MenuEvent {
        id: MenuId::new(action.as_str()),
    }
}

/// The ports of one rig and the rig.
struct Ipc {
    rig: CallRig,
    clipboard: Arc<FakeClipboard>,
    folder: Arc<FakeFolder>,
    save: Arc<FakeSave>,
    root: PathBuf,
}

/// A started call part over a fake clipboard, folder opener and save dialog.
fn ipc() -> Ipc {
    let rig = CallRig::bare();
    let clipboard = Arc::new(FakeClipboard::new());
    let folder = Arc::new(FakeFolder::default());
    let save = Arc::new(FakeSave::default());
    rig.start_with(
        call_shell_support::WavSource::new(),
        FakeDisk::with_available(100_000_000_000),
        plain_opener(),
        clipboard.clone(),
        folder.clone(),
        save.clone(),
    );
    let root = rig.dir.path().join("calls");
    Ipc {
        rig,
        clipboard,
        folder,
        save,
        root,
    }
}

impl Ipc {
    fn handle(&self) -> &tauri::AppHandle<MockRuntime> {
        self.rig.handle()
    }

    fn root_text(&self) -> String {
        wire_root(&self.root)
    }

    fn reference(&self, id: &str) -> CallRef {
        CallRef {
            root: self.root_text(),
            id: id.to_string(),
        }
    }

    fn windows(&self) -> usize {
        self.handle().webview_windows().len()
    }

    /// Opens the Calls window through the product's route and waits for it.
    #[track_caller]
    fn open_window(&self, target: Option<CallRef>) -> WebviewWindow<MockRuntime> {
        call::open_calls(self.handle(), target);
        self.wait_window()
    }

    #[track_caller]
    fn wait_window(&self) -> WebviewWindow<MockRuntime> {
        assert!(
            eventually(|| self.handle().get_webview_window(LABEL).is_some()),
            "the `{LABEL}` window did not appear"
        );
        self.handle()
            .get_webview_window(LABEL)
            .expect("the calls window")
    }

    /// The only `.voicen-tmp` leftovers anywhere under `dir`.
    fn tmp_files(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let Ok(rd) = fs::read_dir(dir) else {
            return out;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_dir() {
                out.extend(Ipc::tmp_files(&path));
            } else if path.to_string_lossy().contains("voicen-tmp") {
                out.push(path);
            }
        }
        out
    }

    /// Records one real call (the tone source), then makes of it the fixture's ready call
    /// `READY_ID` (its meta, its transcript) under the calls root, and removes the recorded
    /// folder. Returns nothing: the call is read back through the commands.
    #[track_caller]
    fn plant_ready(&self) {
        let recorded = fs::read_dir(&self.root)
            .expect("the calls root")
            .flatten()
            .map(|e| e.path())
            .find(|p| p.is_dir())
            .expect("a recorded call folder (call `record_one` first)");
        let target = self.root.join(READY_ID);
        fs::create_dir_all(&target).expect("ready folder");
        for file in ["mic.opus", "system.opus"] {
            fs::copy(recorded.join(file), target.join(file)).expect("copy track");
        }
        let mut meta: Value =
            serde_json::from_slice(&fs::read(recorded.join("meta.json")).expect("meta.json"))
                .expect("meta is JSON");
        meta["id"] = json!(READY_ID);
        meta["title"] = json!("Weekly sync");
        meta["started_at"] = json!("2026-10-29T10:00:00+03:00");
        meta["duration_ms"] = json!(3_600_000);
        meta["state"] = json!("ready");
        meta["failure"] = Value::Null;
        meta["stop_reason"] = Value::Null;
        meta["speakers"] = json!([
            {"id": "me", "name": "Me"},
            {"id": "s1", "name": "Other party"}
        ]);
        fs::write(target.join("meta.json"), meta.to_string()).expect("write meta");
        fs::write(target.join("transcript.json"), TRANSCRIPT_TEXT).expect("write transcript");
        fs::remove_dir_all(&recorded).expect("remove the recorded folder");
    }

    /// A damaged call: a folder with a track and no meta.json.
    fn plant_damaged(&self) {
        let dir = self.root.join(DAMAGED_ID);
        fs::create_dir_all(&dir).expect("damaged folder");
        fs::write(dir.join("mic.opus"), b"x").expect("track");
    }

    /// `export_bytes` of the ready call, the bytes copy and export share (core's own call).
    fn expected_bytes(&self, format: Format) -> Vec<u8> {
        let store = self
            .handle()
            .try_state::<Arc<CallStore>>()
            .expect("the call part manages the store");
        let calls = self.rig.service.snapshot().calls.clone();
        store
            .export_bytes(&calls, &self.root_text(), READY_ID, format)
            .unwrap_or_else(|e| panic!("export_bytes of the planted call: {e:?}"))
    }
}

/// Records one short call on a rig whose part was started over the tone source, so a recorded
/// folder exists to be turned into the ready call.
fn recorded_ipc() -> Ipc {
    recorded_with(None)
}

/// [`recorded_ipc`] with `clipboard` as the part's port (the fake one when `None`). Returns
/// once the stopped call's pass is over too (no key: it ends `engine_not_set_up` at once, T-291),
/// through the hang-bounded [`wait_idle`], so a caller's listener never hears that pass's
/// `calls://changed` and `plant_ready` never removes a folder under a running pass.
fn recorded_with(clipboard_port: Option<Arc<dyn Clipboard>>) -> Ipc {
    let source = call_shell_support::WavSource::new();
    let rig = CallRig::bare();
    let clipboard = Arc::new(FakeClipboard::new());
    let folder = Arc::new(FakeFolder::default());
    let save = Arc::new(FakeSave::default());
    rig.start_with(
        source.clone(),
        FakeDisk::with_available(100_000_000_000),
        plain_opener(),
        clipboard_port.unwrap_or_else(|| clipboard.clone()),
        folder.clone(),
        save.clone(),
    );
    let root = rig.dir.path().join("calls");
    let ipc = Ipc {
        rig,
        clipboard,
        folder,
        save,
        root,
    };
    call::request(ipc.handle(), CallRequest::Record(CallSource::Switch));
    assert!(eventually(|| ipc.rig.recording()), "the call did not start");
    source.pump();
    ipc.rig.stop_call();
    assert!(eventually(|| !ipc.rig.recording()), "the call did not stop");
    wait_idle(&queue_of(ipc.handle()));
    ipc
}

/// Invokes `cmd` from `window`, from the window's own URL, like its page does.
fn invoke(window: &WebviewWindow<MockRuntime>, cmd: &str, args: Value) -> Result<Value, Value> {
    get_ipc_response(
        window,
        InvokeRequest {
            cmd: cmd.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: window.url().expect("window url"),
            body: InvokeBody::Json(args),
            headers: Default::default(),
            invoke_key: tauri::test::INVOKE_KEY.to_string(),
        },
    )
    .map(|body| body.deserialize::<Value>().expect("response is JSON"))
}

/// `invoke` that must resolve.
#[track_caller]
fn ok(window: &WebviewWindow<MockRuntime>, cmd: &str, args: Value) -> Value {
    invoke(window, cmd, args).unwrap_or_else(|e| panic!("{cmd} rejected: {e}"))
}

/// Every payload of `event` heard through `target`, in order.
fn payloads(target: &impl Listener<MockRuntime>, event: &str) -> Receiver<Value> {
    let (tx, rx) = mpsc::channel();
    target.listen(event, move |e| {
        let _ = tx.send(serde_json::from_str(e.payload()).expect("event payload is JSON"));
    });
    rx
}

/// [`payloads`] on the whole app: hears every emit, whatever its target.
fn any_payloads(app: &tauri::AppHandle<MockRuntime>, event: &str) -> Receiver<Value> {
    let (tx, rx) = mpsc::channel();
    app.listen_any(event, move |e| {
        let _ = tx.send(serde_json::from_str(e.payload()).expect("event payload is JSON"));
    });
    rx
}

/// Moves what `rx` holds into `heard`.
fn drain(rx: &Receiver<Value>, heard: &mut Vec<Value>) {
    loop {
        match rx.try_recv() {
            Ok(v) => heard.push(v),
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => return,
        }
    }
}

fn count_of(heard: &[Value], want: &Value) -> usize {
    heard.iter().filter(|v| *v == want).count()
}

// ---- the window ---------------------------------------------------------------------------

#[test]
fn the_tray_calls_item_opens_one_calls_window_and_a_second_click_no_second() {
    // Acceptance 1 (I2, T054): a click on "Calls" makes the `calls` window at `/calls` through the
    // opener thread, and the caller does not wait for it. A second click makes no second window
    // (the count of windows stays) and the request is still counted. Bite: `open_calls` left a
    // counter (no window); a window built per request (a duplicate-label error, or a second
    // window); the window built on the caller's thread.
    let _serial = serial();
    let ipc = ipc();
    assert_eq!(ipc.handle().get_webview_window(LABEL).map(|_| ()), None);

    tray::on_menu_event(ipc.handle(), menu_item(TrayAction::OpenCalls));
    let window = ipc.wait_window();
    assert_eq!(window.url().expect("url").path(), "/calls");
    let with_calls = ipc.windows();

    tray::on_menu_event(ipc.handle(), menu_item(TrayAction::OpenCalls));
    assert!(
        eventually(|| call::calls_opened(ipc.handle()) == 2),
        "the second click did not reach open_calls"
    );
    assert!(
        holds_for_a_while(|| ipc.windows() == with_calls),
        "a second click made another window"
    );
}

#[test]
fn an_open_with_a_target_on_a_fresh_window_emits_calls_open_once_after_the_first_list() {
    // Acceptance 1 (I2, T055): `open_calls(Some({root,id}))` on a window that does not exist yet
    // delivers `calls://open {root,id}` exactly once, and not before the page's listeners exist:
    // the page sends its first `calls_list` only after registering them, so nothing is emitted
    // while the window is merely built, the event comes after that first list, and a second list
    // adds none. The subscription is made first and the payload matched (F-018). Bite: emit
    // right after the window is created (heard before the first list); the pending target never
    // emitted; emitted on every `calls_list`; emitted twice (`emit` and `emit_to`).
    let _serial = serial();
    let ipc = ipc();
    let want = json!({ "root": ipc.root_text(), "id": READY_ID });
    let heard_any = any_payloads(ipc.handle(), OPEN);

    let window = ipc.open_window(Some(ipc.reference(READY_ID)));
    let mut heard = Vec::new();
    assert!(
        holds_for_a_while(|| {
            drain(&heard_any, &mut heard);
            heard.is_empty()
        }),
        "calls://open was emitted before the page's first calls_list: {heard:?}"
    );

    ok(&window, "calls_list", json!({}));
    assert!(
        eventually(|| {
            drain(&heard_any, &mut heard);
            count_of(&heard, &want) >= 1
        }),
        "no calls://open {want} after the first calls_list; heard {heard:?}"
    );
    ok(&window, "calls_list", json!({}));
    assert!(
        holds_for_a_while(|| {
            drain(&heard_any, &mut heard);
            heard == vec![want.clone()]
        }),
        "calls://open must be heard exactly once: {heard:?}"
    );
}

#[test]
fn an_open_with_a_target_on_a_listening_window_emits_at_once_and_a_bare_open_none() {
    // Acceptance 1 (I2, T055): when the window already listed (its listeners exist), a targeted
    // open emits exactly one `calls://open` without another list, and creates no second window;
    // an open without a target emits nothing. Bite: a pending target that waits for a list that
    // never comes again; a bare open that emits an empty target; a second window.
    let _serial = serial();
    let ipc = ipc();
    let window = ipc.open_window(None);
    ok(&window, "calls_list", json!({}));
    let windows = ipc.windows();
    let heard_any = any_payloads(ipc.handle(), OPEN);
    let mut heard = Vec::new();

    call::open_calls(ipc.handle(), None);
    assert!(
        eventually(|| call::calls_opened(ipc.handle()) == 2),
        "the bare open was not posted"
    );
    let want = json!({ "root": ipc.root_text(), "id": READY_ID });
    call::open_calls(ipc.handle(), Some(ipc.reference(READY_ID)));
    assert!(
        eventually(|| {
            drain(&heard_any, &mut heard);
            count_of(&heard, &want) >= 1
        }),
        "no calls://open for the warm window; heard {heard:?}"
    );
    assert!(
        holds_for_a_while(|| {
            drain(&heard_any, &mut heard);
            heard == vec![want.clone()] && ipc.windows() == windows
        }),
        "exactly one calls://open and no new window: {heard:?}"
    );
}

// ---- the five commands --------------------------------------------------------------------

#[test]
fn list_and_get_answer_the_wire_fixture_shapes_for_a_planted_call() {
    // Acceptance 2 (T054, P-010): `calls_list` and `calls_get` of a planted ready call equal
    // `e2e/fixtures/calls-wire.json` (the fixture's ready entry and detail, root being the
    // test's), a damaged folder lists as `damaged` with `durationMs: null`, and a missing call
    // is the fixture's `notFound`. Bite: a field renamed or snake_cased, a state spelled another
    // way, `failReason` serialised as null, a command that answers its own shape instead of
    // core's builders.
    let _serial = serial();
    let ipc = recorded_ipc();
    ipc.plant_ready();
    let window = ipc.open_window(None);
    let fixture = fixture();
    let root = ipc.root_text();

    let mut ready = fixture["list"]["calls"][3].clone();
    ready["root"] = json!(root);
    assert_eq!(
        ready["id"],
        json!(READY_ID),
        "premise: the fixture's ready entry"
    );
    assert_eq!(
        ok(&window, "calls_list", json!({})),
        json!({ "calls": [ready.clone()], "unavailableRoots": [] })
    );

    let mut detail = fixture["detail"].clone();
    detail["summary"]["root"] = json!(root);
    assert_eq!(
        ok(
            &window,
            "calls_get",
            json!({ "root": root, "id": READY_ID })
        ),
        detail
    );
    assert_eq!(
        invoke(
            &window,
            "calls_get",
            json!({ "root": root, "id": "2026-10-01_000000" })
        ),
        Err(fixture["errors"]["notFound"].clone()),
        "a gone call"
    );
}

#[test]
fn a_foreign_root_or_a_bad_id_is_not_found_and_no_port_is_touched() {
    // Acceptance 2 (I3, P-009, T054): every command answers the fixture's `notFound` for a root
    // that settings do not list, a real folder included, and for an id outside the grammar, and
    // the fake opener, clipboard and save dialog are never called (the dialog is not even
    // shown). Bite: a command that joins the wire root as a path; one that checks the disk
    // before the guard; the dialog shown before the guard; the opener called on a guess.
    let _serial = serial();
    let ipc = recorded_ipc();
    ipc.plant_ready();
    let window = ipc.open_window(None);
    let stranger = TempDir::new();
    fs::create_dir(stranger.path().join(READY_ID)).expect("stranger call folder");
    let not_found = fixture()["errors"]["notFound"].clone();
    let foreign = wire_root(stranger.path());
    let root = ipc.root_text();

    let cases = [
        json!({ "root": foreign, "id": READY_ID }),
        json!({ "root": root, "id": ".." }),
        json!({ "root": root, "id": "../calls" }),
        json!({ "root": "", "id": READY_ID }),
    ];
    for args in &cases {
        for cmd in ["calls_get", "calls_copy_markdown", "calls_open_folder"] {
            assert_eq!(
                invoke(&window, cmd, args.clone()),
                Err(not_found.clone()),
                "{cmd} {args}"
            );
        }
        let mut export = args.clone();
        export["format"] = json!("md");
        assert_eq!(
            invoke(&window, "calls_export", export),
            Err(not_found.clone()),
            "{args}"
        );
    }
    assert_eq!(
        ipc.folder.opened(),
        Vec::<PathBuf>::new(),
        "the opener was called"
    );
    assert_eq!(
        ipc.clipboard.texts(),
        Vec::<String>::new(),
        "the clipboard was written"
    );
    assert_eq!(ipc.save.asked(), vec![], "the save dialog was shown");
}

#[test]
fn open_folder_opens_the_guarded_folder_also_of_a_damaged_call() {
    // Acceptance 2 (I3, FR-033, T054): `calls_open_folder` answers null and the fake opener gets
    // exactly `<root>/<id>` for a ready call and for a damaged one (FR-033 offers it on damaged
    // rows); a gone call is `notFound` and adds no open. Bite: the folder taken from a lookup
    // that refuses a damaged call (`ioFailed`); the opener given the root or the wire text.
    let _serial = serial();
    let ipc = recorded_ipc();
    ipc.plant_ready();
    ipc.plant_damaged();
    let window = ipc.open_window(None);
    let root = ipc.root_text();

    for id in [READY_ID, DAMAGED_ID] {
        assert_eq!(
            ok(
                &window,
                "calls_open_folder",
                json!({ "root": root, "id": id })
            ),
            Value::Null,
            "{id}"
        );
    }
    assert_eq!(
        ipc.folder.opened(),
        vec![ipc.root.join(READY_ID), ipc.root.join(DAMAGED_ID)]
    );
    assert_eq!(
        invoke(
            &window,
            "calls_open_folder",
            json!({ "root": root, "id": "2026-10-01_000000" })
        ),
        Err(fixture()["errors"]["notFound"].clone())
    );
    assert_eq!(ipc.folder.opened().len(), 2, "a gone call opened nothing");
}

#[test]
fn a_failing_folder_opener_is_io_failed() {
    // FR-033 (swallowed error, T054): the opener fails once for a guarded folder; the command
    // answers the contract's `ioFailed` (fixture `errors.ioFailed`: access_denied for
    // PermissionDenied), not null; the opener was asked for exactly `<root>/<id>`. The next
    // open answers null. Bite: `let _ = opener.open(..); Ok(())`, a failure mapped to
    // `notFound`.
    let _serial = serial();
    let ipc = recorded_ipc();
    ipc.plant_ready();
    let window = ipc.open_window(None);
    let args = json!({ "root": ipc.root_text(), "id": READY_ID });
    ipc.folder.fail_next(io::ErrorKind::PermissionDenied);

    assert_eq!(
        invoke(&window, "calls_open_folder", args.clone()),
        Err(fixture()["errors"]["ioFailed"].clone())
    );
    assert_eq!(ipc.folder.opened(), vec![ipc.root.join(READY_ID)]);
    assert_eq!(ok(&window, "calls_open_folder", args), Value::Null);
}

#[test]
fn an_app_without_a_call_part_answers_an_empty_list_and_not_found() {
    // T-142 analysis (open design points): `build_app` alone manages no call part; a `calls`
    // window made by hand there gets an empty list and `notFound`, not a panic or a refusal of
    // every invoke (`State<..>` would refuse). Bite: the commands taking `State<Arc<CallStore>>`.
    let _serial = serial();
    let rig = CallRig::bare();
    let window = WebviewWindowBuilder::new(rig.handle(), LABEL, WebviewUrl::App("calls".into()))
        .build()
        .expect("a calls window");
    assert_eq!(
        ok(&window, "calls_list", json!({})),
        json!({ "calls": [], "unavailableRoots": [] })
    );
    assert_eq!(
        invoke(
            &window,
            "calls_get",
            json!({ "root": "C:\\Calls", "id": READY_ID })
        ),
        Err(fixture()["errors"]["notFound"].clone())
    );
}

// ---- copy ---------------------------------------------------------------------------------

#[test]
fn copy_writes_the_markdown_once_through_the_one_clipboard_port() {
    // Acceptance 4 (I4, R18, T054): `calls_copy_markdown` answers null and the clipboard port the
    // part was given receives exactly one `set_text_excluded_from_history`, with exactly
    // `CallStore::export_bytes(Md)` of the call. A clipboard that fails is `ioFailed` and the
    // call is still one write (no retry path of its own, no second writer); a damaged call (no
    // transcript) is `ioFailed` and writes nothing. Bite: a second clipboard writer in the call
    // part, the text built by another renderer, an error swallowed into null.
    let _serial = serial();
    let ipc = recorded_ipc();
    ipc.plant_ready();
    ipc.plant_damaged();
    let window = ipc.open_window(None);
    let root = ipc.root_text();
    let md = String::from_utf8(ipc.expected_bytes(Format::Md)).expect("Markdown is UTF-8");
    assert!(
        md.contains("Hello there") && md.contains("Weekly sync"),
        "premise: {md}"
    );

    assert_eq!(
        ok(
            &window,
            "calls_copy_markdown",
            json!({ "root": root, "id": READY_ID })
        ),
        Value::Null
    );
    assert_eq!(ipc.clipboard.texts(), vec![md.clone()]);

    ipc.clipboard.set_fail(true);
    let failed = invoke(
        &window,
        "calls_copy_markdown",
        json!({ "root": root, "id": READY_ID }),
    )
    .expect_err("a failing clipboard is an error");
    assert_eq!(failed["code"], json!("ioFailed"), "{failed}");
    assert_eq!(
        ipc.clipboard.texts(),
        vec![md.clone(), md],
        "one more write, no retry"
    );
    ipc.clipboard.set_fail(false);

    let damaged = invoke(
        &window,
        "calls_copy_markdown",
        json!({ "root": root, "id": DAMAGED_ID }),
    )
    .expect_err("a damaged call cannot be copied");
    assert_eq!(damaged["code"], json!("ioFailed"), "{damaged}");
    assert_eq!(
        ipc.clipboard.texts().len(),
        2,
        "a damaged call wrote nothing"
    );
}

#[test]
fn copy_through_the_real_clipboard_carries_the_text_and_the_three_exclusion_formats() {
    // Acceptance 4 (I4, FR-10/FR-022, T054): with the real `WinClipboard` as the call part's
    // port, the clipboard holds the Markdown as CF_UNICODETEXT and the three FR-10 formats
    // (`ExcludeClipboardContentFromMonitorProcessing`, `CanIncludeInClipboardHistory` = 0,
    // `CanUploadToCloudClipboard` = 0), read back with the test's own reader (tests/clipboard.rs).
    // Bite: a call-part writer that sets the text only (e.g. `arboard`-style); a format missing.
    let _serial = serial();
    put_text("an earlier owner's text");
    let ipc = recorded_with(Some(Arc::new(WinClipboard::new())));
    ipc.plant_ready();
    let window = ipc.open_window(None);
    let md = String::from_utf8(ipc.expected_bytes(Format::Md)).expect("Markdown is UTF-8");

    assert_eq!(
        ok(
            &window,
            "calls_copy_markdown",
            json!({ "root": ipc.root_text(), "id": READY_ID })
        ),
        Value::Null
    );
    assert_eq!(
        read_clipboard(),
        ClipboardState {
            text: Some(md),
            exclude_from_monitor: true,
            can_include_in_history: Some(0),
            can_upload_to_cloud: Some(0),
        }
    );
}

// ---- export -------------------------------------------------------------------------------

#[test]
fn a_cancelled_save_dialog_returns_saved_false_and_writes_nothing() {
    // Acceptance 3 (failure branch, I5, T054): the dialog is asked once (Markdown), answers
    // "cancelled" (`None`), and `calls_export` answers `{saved: false}`; the target folder and
    // the calls root are byte-for-byte what they were, no `*.voicen-tmp` anywhere. Bite: a
    // cancel turned into an error or into `{saved: true}`; `export_to` called with a default
    // target (a file or a tmp appears); the bytes written to the root.
    let _serial = serial();
    let ipc = recorded_ipc();
    ipc.plant_ready();
    let window = ipc.open_window(None);
    let out = TempDir::new();
    let listing = |dir: &Path| {
        let mut v: Vec<String> = fs::read_dir(dir)
            .expect("list")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    };
    let (root_before, out_before) = (listing(&ipc.root), listing(out.path()));
    ipc.save.answer(None);

    assert_eq!(
        ok(
            &window,
            "calls_export",
            json!({ "root": ipc.root_text(), "id": READY_ID, "format": "md" })
        ),
        json!({ "saved": false })
    );
    let asked = ipc.save.asked();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0].1, Format::Md);
    assert!(!asked[0].0.is_empty(), "a suggested file name");
    assert_eq!(listing(out.path()), out_before, "the target folder changed");
    assert_eq!(listing(&ipc.root), root_before, "the calls root changed");
    assert_eq!(Ipc::tmp_files(&ipc.root), Vec::<PathBuf>::new());
    assert_eq!(Ipc::tmp_files(out.path()), Vec::<PathBuf>::new());
}

#[test]
fn a_picked_target_gets_exactly_the_export_bytes_of_the_format() {
    // Acceptance 2 (I5, T054): a pick of `<out>/a.md` writes `export_bytes(Md)`, a pick of
    // `<out>/b.json` writes `export_bytes(Json)` (the asked format reaches the dialog and the
    // bytes), each answers `{saved: true}`, and nothing but the two targets is in `out`. A
    // target in a folder that is not there is `ioFailed` and leaves nothing (no folder, no tmp).
    // Bite: the format ignored (Markdown for json); the bytes written outside `export_to` (a tmp
    // left); an error turned into `{saved: true}`.
    let _serial = serial();
    let ipc = recorded_ipc();
    ipc.plant_ready();
    let window = ipc.open_window(None);
    let out = TempDir::new();
    let root = ipc.root_text();

    for (name, format, wire) in [("a.md", Format::Md, "md"), ("b.json", Format::Json, "json")] {
        ipc.save.answer(Some(out.path().join(name)));
        assert_eq!(
            ok(
                &window,
                "calls_export",
                json!({ "root": root, "id": READY_ID, "format": wire })
            ),
            json!({ "saved": true }),
            "{name}"
        );
        assert_eq!(
            fs::read(out.path().join(name)).expect("the target"),
            ipc.expected_bytes(format),
            "{name}"
        );
        assert_eq!(ipc.save.asked().last().map(|a| a.1), Some(format));
    }
    let mut names: Vec<String> = fs::read_dir(out.path())
        .expect("list")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, vec!["a.md".to_string(), "b.json".to_string()]);

    ipc.save
        .answer(Some(out.path().join("missing").join("c.md")));
    let failed = invoke(
        &window,
        "calls_export",
        json!({ "root": root, "id": READY_ID, "format": "md" }),
    )
    .expect_err("a target in a missing folder fails");
    assert_eq!(failed["code"], json!("ioFailed"), "{failed}");
    assert!(!out.path().join("missing").exists(), "no folder was made");
    assert_eq!(Ipc::tmp_files(out.path()), Vec::<PathBuf>::new());
}

#[test]
fn a_failing_save_dialog_is_io_failed_not_a_cancel_and_writes_nothing() {
    // I5 (swallowed error, T054): a dialog that fails (the port's `Err`) is the contract's
    // `ioFailed` (fixture `errors.ioFailed`: access_denied for PermissionDenied), not
    // `{saved: false}` and not `{saved: true}`; the dialog failed once (one ask), the target
    // folder and the calls root are unchanged, no `*.voicen-tmp`. A later ask works again.
    // Bite: `pick(..).unwrap_or(None)` (a cancel), an error turned into success, `export_to` on
    // a default target after the failure.
    let _serial = serial();
    let ipc = recorded_ipc();
    ipc.plant_ready();
    let window = ipc.open_window(None);
    let out = TempDir::new();
    let root = ipc.root_text();
    let listing = |dir: &Path| {
        let mut v: Vec<String> = fs::read_dir(dir)
            .expect("list")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    };
    let (root_before, out_before) = (listing(&ipc.root), listing(out.path()));
    ipc.save.answer(Some(out.path().join("never.md")));
    ipc.save.fail_next(io::ErrorKind::PermissionDenied);

    let failed = invoke(
        &window,
        "calls_export",
        json!({ "root": root, "id": READY_ID, "format": "md" }),
    )
    .expect_err("a failing dialog is an error");
    assert_eq!(failed, fixture()["errors"]["ioFailed"].clone());
    assert_eq!(ipc.save.asked().len(), 1, "the dialog was asked once");
    assert_eq!(listing(out.path()), out_before, "the target folder changed");
    assert_eq!(listing(&ipc.root), root_before, "the calls root changed");
    assert_eq!(Ipc::tmp_files(&ipc.root), Vec::<PathBuf>::new());
    assert_eq!(Ipc::tmp_files(out.path()), Vec::<PathBuf>::new());

    assert_eq!(
        ok(
            &window,
            "calls_export",
            json!({ "root": root, "id": READY_ID, "format": "md" })
        ),
        json!({ "saved": true }),
        "the next ask works"
    );
}

#[test]
fn a_start_and_a_stop_emit_one_changed_each_to_the_calls_window_only() {
    // Acceptance 2 (I6, T054): through `call::request`, a start emits one `calls://changed
    // {root, id}` of the new call's folder and the stop one more, heard by the `calls` window and
    // not by the `settings` window (`emit_to`, not `emit`). T-291: the stopped call's pass ends
    // next (no key, so `engine_not_set_up`: it never wrote `transcribing`, hence its end emit
    // only), a third `{root, id}` once the pass queue is idle; the app-wide listener hears
    // exactly the three. Subscribed before the action, matched on `{root, id}` (F-018); the
    // waits are on the session state, the queue and the events (F-031). Bite: no emit at the
    // start, at a stop or at the pass end; a start emit for a pass that never wrote
    // `transcribing` (four); `app.emit` to every window; the id of another call; an emit under
    // the session lock that waits for the listener; two emits per stop.
    let _serial = serial();
    let source = call_shell_support::WavSource::new();
    let rig = CallRig::bare();
    rig.start(
        source.clone(),
        FakeDisk::with_available(100_000_000_000),
        plain_opener(),
    );
    let root = rig.dir.path().join("calls");
    let calls_window = {
        call::open_calls(rig.handle(), None);
        assert!(
            eventually(|| rig.handle().get_webview_window(LABEL).is_some()),
            "no calls window"
        );
        rig.handle()
            .get_webview_window(LABEL)
            .expect("calls window")
    };
    settings_window::open(rig.handle(), SettingsTab::Engine, None).expect("settings window");
    let settings = rig
        .handle()
        .get_webview_window(settings_window::LABEL)
        .expect("settings window");
    let on_calls = payloads(&calls_window, CHANGED);
    let on_settings = payloads(&settings, CHANGED);
    let on_app = any_payloads(rig.handle(), CHANGED);
    let (mut calls_heard, mut settings_heard, mut app_heard) = (Vec::new(), Vec::new(), Vec::new());

    call::request(rig.handle(), CallRequest::Record(CallSource::Switch));
    assert!(eventually(|| rig.recording()), "the call did not start");
    let id = fs::read_dir(&root)
        .expect("the calls root")
        .flatten()
        .find(|e| e.path().is_dir())
        .expect("the call folder")
        .file_name()
        .to_string_lossy()
        .into_owned();
    let want = json!({ "root": wire_root(&root), "id": id });
    assert!(
        eventually(|| {
            drain(&on_calls, &mut calls_heard);
            count_of(&calls_heard, &want) >= 1
        }),
        "no calls://changed {want} at the start; heard {calls_heard:?}"
    );

    source.pump();
    rig.stop_call();
    assert!(eventually(|| !rig.recording()), "the call did not stop");
    assert!(
        eventually(|| {
            drain(&on_calls, &mut calls_heard);
            count_of(&calls_heard, &want) >= 2
        }),
        "no second calls://changed at the stop; heard {calls_heard:?}"
    );
    // The stopped call's pass, queued at the stop, runs and ends: its one end emit.
    wait_idle(&queue_of(rig.handle()));
    assert!(
        eventually(|| {
            drain(&on_calls, &mut calls_heard);
            count_of(&calls_heard, &want) >= 3
        }),
        "no calls://changed at the pass end; heard {calls_heard:?}"
    );
    assert!(
        holds_for_a_while(|| {
            drain(&on_calls, &mut calls_heard);
            drain(&on_settings, &mut settings_heard);
            drain(&on_app, &mut app_heard);
            count_of(&calls_heard, &want) == 3 && settings_heard.is_empty()
        }),
        "calls heard {calls_heard:?}, settings heard {settings_heard:?}: want {want} three times \
         and nothing for settings"
    );
    assert_eq!(
        app_heard,
        vec![want.clone(), want.clone(), want],
        "the app-wide listener hears exactly the three emits"
    );
}

// ---- rename and delete (T-153) ------------------------------------------------------------
//
// Signatures this part assumes (the developer's target; the commands do not exist yet, so every
// test below is red as a refusal "not found" of the command, and the real-lock tests too). Windows
// CI only (decision #5, verify_exception of T-153): `wip/T-153` is the evidence. Commands, args
// and errors as contracts/ipc.md:
//
// ```text
// calls_rename          {root, id, title}           -> CallSummary   emptyName recordingCall notFound ioFailed
// calls_rename_speaker  {root, id, speaker, name}   -> CallDetail    emptyName recordingCall notFound ioFailed
// calls_delete          {root, id}                  -> null          recordingCall inUse{file} ioFailed
// calls://changed {root, id} to the `calls` window, once per successful rename / delete, none on
// a refusal.
// ```

use std::collections::BTreeMap;
use std::os::windows::fs::OpenOptionsExt;

/// FILE_SHARE_READ: other openers may read, not write or delete (the precedent of
/// `local_models.rs`).
const FILE_SHARE_READ: u32 = 0x1;

/// Every file of `dir` by name with its bytes (not recursive: a call folder is flat).
fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display()))
        .flatten()
        .filter(|e| e.path().is_file())
        .map(|e| {
            (
                e.file_name().to_string_lossy().into_owned(),
                fs::read(e.path()).expect("read a call file"),
            )
        })
        .collect()
}

fn error(name: &str) -> Value {
    fixture()["errors"][name].clone()
}

fn json_of(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).expect("read json")).expect("json file")
}

/// The ready call's summary as the fixture has it, under the test's root, with `title`.
fn summary_with(ipc: &Ipc, title: &str) -> Value {
    let mut ready = fixture()["list"]["calls"][3].clone();
    ready["root"] = json!(ipc.root_text());
    ready["title"] = json!(title);
    ready
}

/// A rig that is recording (not stopped): the rig, its source and the recording call's id.
fn recording_ipc() -> (Ipc, Arc<call_shell_support::WavSource>, String) {
    let source = call_shell_support::WavSource::new();
    let rig = CallRig::bare();
    let clipboard = Arc::new(FakeClipboard::new());
    let folder = Arc::new(FakeFolder::default());
    let save = Arc::new(FakeSave::default());
    rig.start_with(
        source.clone(),
        FakeDisk::with_available(100_000_000_000),
        plain_opener(),
        clipboard.clone(),
        folder.clone(),
        save.clone(),
    );
    let root = rig.dir.path().join("calls");
    let ipc = Ipc {
        rig,
        clipboard,
        folder,
        save,
        root,
    };
    call::request(ipc.handle(), CallRequest::Record(CallSource::Switch));
    assert!(eventually(|| ipc.rig.recording()), "the call did not start");
    let id = fs::read_dir(&ipc.root)
        .expect("the calls root")
        .flatten()
        .find(|e| e.path().is_dir())
        .expect("the call folder")
        .file_name()
        .to_string_lossy()
        .into_owned();
    (ipc, source, id)
}

#[test]
fn rename_returns_the_summary_and_the_three_files_carry_the_new_title() {
    // Acceptance 1 (T076): `calls_rename` of the planted ready call answers the CallSummary with
    // the new title (the fixture's ready entry otherwise unchanged) and `meta.json`,
    // `transcript.md` and `transcript.json` all carry it; the tracks are byte-identical. Bite:
    // the command answers the old summary; only meta.json written; the transcripts not
    // re-rendered; a title trimmed or changed; the tracks rewritten.
    let _serial = serial();
    let ipc = recorded_ipc();
    ipc.plant_ready();
    let window = ipc.open_window(None);
    let dir = ipc.root.join(READY_ID);
    let before = snapshot(&dir);

    let got = ok(
        &window,
        "calls_rename",
        json!({ "root": ipc.root_text(), "id": READY_ID, "title": "Renamed call" }),
    );

    assert_eq!(got, summary_with(&ipc, "Renamed call"));
    assert_eq!(json_of(&dir.join("meta.json"))["title"], "Renamed call");
    assert_eq!(
        json_of(&dir.join("transcript.json"))["title"],
        "Renamed call"
    );
    let md = String::from_utf8(fs::read(dir.join("transcript.md")).expect("transcript.md"))
        .expect("md is utf-8");
    assert!(md.contains("Renamed call"), "transcript.md: {md}");
    let after = snapshot(&dir);
    for track in ["mic.opus", "system.opus"] {
        assert_eq!(after[track], before[track], "{track} untouched");
    }
    assert_eq!(
        ok(
            &window,
            "calls_get",
            json!({ "root": ipc.root_text(), "id": READY_ID })
        )["summary"]["title"],
        "Renamed call",
        "the call reads back with the new title"
    );
}

#[test]
fn rename_speaker_returns_the_detail_and_the_files_carry_the_name() {
    // Acceptance 1 (T076): `calls_rename_speaker` s1 answers the CallDetail (the fixture's, root
    // the test's) with the new name for s1 and the other speaker as it was; `meta.json`,
    // `transcript.json` and `transcript.md` carry it. Bite: the old detail answered; the wrong
    // speaker renamed; only meta.json written; the lines changed.
    let _serial = serial();
    let ipc = recorded_ipc();
    ipc.plant_ready();
    let window = ipc.open_window(None);
    let dir = ipc.root.join(READY_ID);

    let got = ok(
        &window,
        "calls_rename_speaker",
        json!({ "root": ipc.root_text(), "id": READY_ID, "speaker": "s1", "name": "Dana" }),
    );

    let mut want = fixture()["detail"].clone();
    want["summary"]["root"] = json!(ipc.root_text());
    want["speakers"][1]["name"] = json!("Dana");
    assert_eq!(got, want);
    let named = |v: &Value| -> Vec<(String, String)> {
        v["speakers"]
            .as_array()
            .expect("speakers")
            .iter()
            .map(|s| {
                (
                    s["id"].as_str().expect("id").to_string(),
                    s["name"].as_str().expect("name").to_string(),
                )
            })
            .collect()
    };
    let expected = vec![
        ("me".to_string(), "Me".to_string()),
        ("s1".to_string(), "Dana".to_string()),
    ];
    assert_eq!(named(&json_of(&dir.join("meta.json"))), expected);
    assert_eq!(named(&json_of(&dir.join("transcript.json"))), expected);
    let md = String::from_utf8(fs::read(dir.join("transcript.md")).expect("transcript.md"))
        .expect("md is utf-8");
    assert!(md.contains("Dana"), "transcript.md: {md}");
}

#[test]
fn an_empty_or_blank_name_is_empty_name_and_every_file_is_byte_identical() {
    // Acceptance 1 (T076, failure branch): '' and '   ' for the title and for a speaker name are
    // `{code: emptyName}`, nothing is written (the folder's files are byte-identical), and an
    // unknown speaker id is `notFound`. Bite: a refusal after a partial write; the blank title
    // stored; the speaker check missing (a rename of nobody answers Ok).
    let _serial = serial();
    let ipc = recorded_ipc();
    ipc.plant_ready();
    let window = ipc.open_window(None);
    let dir = ipc.root.join(READY_ID);
    let before = snapshot(&dir);
    let root = ipc.root_text();

    for blank in ["", "   "] {
        assert_eq!(
            invoke(
                &window,
                "calls_rename",
                json!({ "root": root, "id": READY_ID, "title": blank })
            ),
            Err(error("emptyName")),
            "title {blank:?}"
        );
        assert_eq!(
            invoke(
                &window,
                "calls_rename_speaker",
                json!({ "root": root, "id": READY_ID, "speaker": "s1", "name": blank })
            ),
            Err(error("emptyName")),
            "speaker name {blank:?}"
        );
    }
    assert_eq!(
        invoke(
            &window,
            "calls_rename_speaker",
            json!({ "root": root, "id": READY_ID, "speaker": "s9", "name": "Dana" })
        ),
        Err(error("notFound")),
        "an unknown speaker"
    );
    assert_eq!(snapshot(&dir), before, "byte-identical after every refusal");
}

#[test]
fn a_foreign_root_or_a_bad_id_is_not_found_for_rename_and_delete_and_no_file_is_touched() {
    // Acceptance 1 (I2, P-009): the three commands answer `notFound` for a root that settings do
    // not list (a real folder with a call in it), for an id outside the grammar and for a call
    // that is not there; the stranger's folder stays byte-identical and still exists. Bite: a
    // command that joins the wire root as a path; a delete that skips the guard.
    let _serial = serial();
    let ipc = recorded_ipc();
    ipc.plant_ready();
    let window = ipc.open_window(None);
    let stranger = TempDir::new();
    let foreign_dir = stranger.path().join(READY_ID);
    fs::create_dir(&foreign_dir).expect("stranger call folder");
    fs::write(foreign_dir.join("mic.opus"), b"x").expect("track");
    fs::write(foreign_dir.join("meta.json"), b"{}").expect("meta");
    let foreign_before = snapshot(&foreign_dir);
    let own_before = snapshot(&ipc.root.join(READY_ID));
    let foreign = wire_root(stranger.path());
    let root = ipc.root_text();

    let cases = [
        (foreign.as_str(), READY_ID),
        (root.as_str(), ".."),
        (root.as_str(), "../calls"),
        (root.as_str(), "2026-10-01_000000"),
        ("", READY_ID),
    ];
    for (r, id) in cases {
        let at = json!({ "root": r, "id": id });
        let mut rename = at.clone();
        rename["title"] = json!("Hijack");
        let mut speaker = at.clone();
        speaker["speaker"] = json!("s1");
        speaker["name"] = json!("Hijack");
        for (cmd, args) in [
            ("calls_rename", rename),
            ("calls_rename_speaker", speaker),
            ("calls_delete", at),
        ] {
            assert_eq!(
                invoke(&window, cmd, args),
                Err(error("notFound")),
                "{cmd} {r:?} {id:?}"
            );
        }
    }
    assert_eq!(
        snapshot(&foreign_dir),
        foreign_before,
        "a foreign root is never touched"
    );
    assert_eq!(snapshot(&ipc.root.join(READY_ID)), own_before);
}

#[test]
fn the_recording_call_is_refused_by_rename_speaker_rename_and_delete_and_its_folder_stays() {
    // Acceptance 1 (T076, failure branch): while this process records the call, all three
    // commands answer `{code: recordingCall}`; the folder keeps its files and its meta.json
    // bytes, and no calls://changed beyond the start's one is emitted. Bite: a delete that goes
    // through `CallStore::delete_folder` without the active check; a rename that writes before
    // the check; an emit on the refusal.
    let _serial = serial();
    let (ipc, source, id) = recording_ipc();
    let window = ipc.open_window(None);
    let dir = ipc.root.join(&id);
    let want = json!({ "root": ipc.root_text(), "id": id });
    let on_app = any_payloads(ipc.handle(), CHANGED);
    let mut heard = Vec::new();
    let names = |d: &Path| -> Vec<String> { snapshot(d).into_keys().collect() };
    let names_before = names(&dir);
    let meta_before = fs::read(dir.join("meta.json")).expect("meta.json");
    let root = ipc.root_text();

    for (cmd, args) in [
        (
            "calls_rename",
            json!({ "root": root, "id": id, "title": "Hijack" }),
        ),
        (
            "calls_rename_speaker",
            json!({ "root": root, "id": id, "speaker": "me", "name": "Hijack" }),
        ),
        ("calls_delete", json!({ "root": root, "id": id })),
    ] {
        assert_eq!(
            invoke(&window, cmd, args),
            Err(error("recordingCall")),
            "{cmd}"
        );
    }
    assert!(dir.is_dir(), "the recording call's folder is still there");
    assert_eq!(names(&dir), names_before);
    assert_eq!(
        fs::read(dir.join("meta.json")).expect("meta.json"),
        meta_before
    );
    assert!(ipc.rig.recording(), "the call is still recording");
    assert!(
        holds_for_a_while(|| {
            drain(&on_app, &mut heard);
            count_of(&heard, &want) == 0
        }),
        "a refusal emitted calls://changed: {heard:?}"
    );

    source.pump();
    ipc.rig.stop_call();
    assert!(eventually(|| !ipc.rig.recording()), "the call did not stop");
}

#[test]
fn delete_of_a_ready_call_is_null_and_the_folder_is_gone_and_a_sibling_stays() {
    // Acceptance 1 (T076): `calls_delete` of the planted ready call answers `null`; its folder
    // is gone, the calls root and a sibling (a damaged call) are untouched; the call no longer
    // reads (`notFound`). Bite: the folder left in place; the sibling or the root removed; a
    // non-null answer; the files removed and the empty folder left.
    let _serial = serial();
    let ipc = recorded_ipc();
    ipc.plant_ready();
    ipc.plant_damaged();
    let window = ipc.open_window(None);
    let sibling = snapshot(&ipc.root.join(DAMAGED_ID));
    let root = ipc.root_text();

    let got = ok(
        &window,
        "calls_delete",
        json!({ "root": root, "id": READY_ID }),
    );

    assert_eq!(got, Value::Null);
    assert!(!ipc.root.join(READY_ID).exists(), "the folder is gone");
    assert!(ipc.root.is_dir());
    assert_eq!(snapshot(&ipc.root.join(DAMAGED_ID)), sibling);
    assert_eq!(
        invoke(
            &window,
            "calls_get",
            json!({ "root": root, "id": READY_ID })
        ),
        Err(error("notFound"))
    );
}

#[test]
fn delete_of_a_damaged_call_removes_its_folder() {
    // Acceptance 1 (T076, FR-037): a damaged call (a track, no meta.json) can be deleted; the
    // folder is gone. Bite: the delete built on the listed entry (ioFailed for a damaged call).
    let _serial = serial();
    let ipc = recorded_ipc();
    ipc.plant_damaged();
    let window = ipc.open_window(None);

    let got = ok(
        &window,
        "calls_delete",
        json!({ "root": ipc.root_text(), "id": DAMAGED_ID }),
    );

    assert_eq!(got, Value::Null);
    assert!(!ipc.root.join(DAMAGED_ID).exists(), "the folder is gone");
}

#[test]
fn a_real_share_lock_on_mic_opus_is_in_use_nothing_is_deleted_and_a_released_file_deletes() {
    // Acceptance 2 (T076, failure branch; decisions #348 Q2): a handle open on `mic.opus` for
    // read with FILE_SHARE_READ only (the `local_models.rs` precedent) gives `{code: inUse,
    // file: "mic.opus"}` with every file of the folder byte-identical (snapshot before and
    // after) and the folder in place. A second holder with std's default share mode (READ |
    // WRITE | DELETE) is still `inUse`: a claim that shares more than DELETE, or opens with
    // access 0 (which skips Windows' sharing check), passes the first holder and fails here.
    // The refusals emit no calls://changed. With the handles dropped the delete succeeds: the
    // folder is gone and one calls://changed {root, id} is heard. Bite: any claim failure
    // swallowed; the claim with access_mode(0) or a share mode of READ | DELETE; a delete that
    // removes the other files before the claim of mic.opus; a delete-on-close that reports
    // success while the folder is still there; the file name a path or missing; the changed
    // event on the refusal.
    let _serial = serial();
    let ipc = recorded_ipc();
    ipc.plant_ready();
    let window = ipc.open_window(None);
    let dir = ipc.root.join(READY_ID);
    let mic = dir.join("mic.opus");
    let root = ipc.root_text();
    let want = json!({ "root": root, "id": READY_ID });
    let on_calls = payloads(&window, CHANGED);
    let mut heard = Vec::new();
    let delete = || {
        invoke(
            &window,
            "calls_delete",
            json!({ "root": root, "id": READY_ID }),
        )
    };
    let in_use = Err(json!({ "code": "inUse", "file": "mic.opus" }));
    assert_eq!(in_use, Err(error("inUse")), "the wire shape of the fixture");

    let before = snapshot(&dir);
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&mic)
        .expect("open mic.opus without FILE_SHARE_DELETE");
    assert_eq!(delete(), in_use, "FILE_SHARE_READ holder");
    assert_eq!(snapshot(&dir), before, "byte-identical, first holder");
    drop(held);

    let held = fs::OpenOptions::new()
        .read(true)
        .open(&mic)
        .expect("open mic.opus with the default share mode");
    assert_eq!(delete(), in_use, "default share mode holder");
    assert_eq!(snapshot(&dir), before, "byte-identical, second holder");
    assert!(
        holds_for_a_while(|| {
            drain(&on_calls, &mut heard);
            heard.is_empty()
        }),
        "a refused delete emitted calls://changed: {heard:?}"
    );
    drop(held);

    assert_eq!(delete(), Ok(Value::Null), "after the handles are dropped");
    assert!(!dir.exists(), "the folder is gone (not delete-pending)");
    assert!(
        eventually(|| {
            drain(&on_calls, &mut heard);
            count_of(&heard, &want) >= 1
        }),
        "no calls://changed after the delete; heard {heard:?}"
    );
    assert!(
        holds_for_a_while(|| {
            drain(&on_calls, &mut heard);
            heard == vec![want.clone()]
        }),
        "exactly one calls://changed for the delete: {heard:?}"
    );
}

#[test]
fn a_successful_rename_and_delete_emit_one_changed_each_to_the_calls_window_and_a_refusal_none() {
    // Acceptance 1 (I2, contracts/ipc.md Events): a successful `calls_rename`, `calls_rename_speaker`
    // and `calls_delete` each emit exactly one `calls://changed {root, id}`, heard by the `calls`
    // window and by the app-wide listener (so three in all), none for the `settings` window; a
    // refusal (emptyName, an unknown speaker, a foreign root) emits nothing. Subscribed before the
    // action, matched on `{root, id}` (F-018). Bite: no emit; an emit on a refusal; `app.emit`
    // to every window; two emits per command; the id of another call.
    let _serial = serial();
    let ipc = recorded_ipc();
    ipc.plant_ready();
    let window = ipc.open_window(None);
    settings_window::open(ipc.handle(), SettingsTab::Engine, None).expect("settings window");
    let settings = ipc
        .handle()
        .get_webview_window(settings_window::LABEL)
        .expect("settings window");
    let root = ipc.root_text();
    let want = json!({ "root": root, "id": READY_ID });
    let on_calls = payloads(&window, CHANGED);
    let on_settings = payloads(&settings, CHANGED);
    let on_app = any_payloads(ipc.handle(), CHANGED);
    let (mut calls_heard, mut settings_heard, mut app_heard) = (Vec::new(), Vec::new(), Vec::new());

    for (cmd, args) in [
        (
            "calls_rename",
            json!({ "root": root, "id": READY_ID, "title": "  " }),
        ),
        (
            "calls_rename_speaker",
            json!({ "root": root, "id": READY_ID, "speaker": "s9", "name": "Dana" }),
        ),
        (
            "calls_rename",
            json!({ "root": "Z:\\not-a-calls-root", "id": READY_ID, "title": "T" }),
        ),
    ] {
        assert!(invoke(&window, cmd, args).is_err(), "{cmd} must refuse");
    }
    assert!(
        holds_for_a_while(|| {
            drain(&on_calls, &mut calls_heard);
            drain(&on_app, &mut app_heard);
            calls_heard.is_empty() && app_heard.is_empty()
        }),
        "a refusal emitted calls://changed: {calls_heard:?} {app_heard:?}"
    );

    ok(
        &window,
        "calls_rename",
        json!({ "root": root, "id": READY_ID, "title": "Renamed call" }),
    );
    assert!(
        eventually(|| {
            drain(&on_calls, &mut calls_heard);
            count_of(&calls_heard, &want) >= 1
        }),
        "no calls://changed after the rename"
    );
    ok(
        &window,
        "calls_rename_speaker",
        json!({ "root": root, "id": READY_ID, "speaker": "s1", "name": "Dana" }),
    );
    assert!(
        eventually(|| {
            drain(&on_calls, &mut calls_heard);
            count_of(&calls_heard, &want) >= 2
        }),
        "no calls://changed after the speaker rename"
    );
    ok(
        &window,
        "calls_delete",
        json!({ "root": root, "id": READY_ID }),
    );
    assert!(
        eventually(|| {
            drain(&on_calls, &mut calls_heard);
            count_of(&calls_heard, &want) >= 3
        }),
        "no calls://changed after the delete; heard {calls_heard:?}"
    );
    assert!(
        holds_for_a_while(|| {
            drain(&on_calls, &mut calls_heard);
            drain(&on_settings, &mut settings_heard);
            drain(&on_app, &mut app_heard);
            calls_heard.len() == 3 && settings_heard.is_empty()
        }),
        "calls heard {calls_heard:?}, settings heard {settings_heard:?}: want {want} three times"
    );
    assert_eq!(
        app_heard,
        vec![want.clone(), want.clone(), want],
        "the app-wide listener hears exactly the three emits"
    );
}

// ---- T-147: calls_transcribe and the restart of a cut pass ---------------------------------------
//
// The command (contracts/ipc.md `calls_transcribe {root, id} -> CallSummary`, errors recordingCall,
// notFound, ioFailed) does not exist yet: every test below that invokes it is red as the command's
// "not found" refusal, and the relaunch test ends at its premise (the child's invoke is refused).
// Windows CI only (decision #5, verify_exception of T-147): `wip/T-147` is the evidence.
//
// The invariants (the task's analysis): (I1) the command is the only UI route into the one
// managed `PassQueue`: `{root, id}` through `CallStore::folder` (a bad root or id is `notFound`,
// nothing touched), then `PassQueue::transcribe` only; (I2) Ok means queued or running, the answer
// is that call's summary with `state: queued`, and a refusal (recordingCall, notFound, ioFailed)
// leaves meta.json, transcript.* and the queue unchanged; (I3) a pass cut by a process exit (meta
// left `transcribing`) runs again exactly once at the next start and ends `ready`.
//
// The pass runs against `pass_mock_support::Mock` (a raw-TCP OpenAI-compatible server on
// loopback); the key lives in a `FakeCredentialStore` the settings service writes and the pass
// reads. Which track was uploaded is told by the transcript: the mock answers `hello`, the kept
// mic segment of the planted failed call says `KEPT_MIC`.

/// The text of the mic segment a planted `failed` call keeps (`results.mic = done`).
const KEPT_MIC: &str = "kept mic line";
/// The child entry's mode, the mock's URL and the handshake dir (as `call_lifecycle.rs`).
const CHILD_MODE_VAR: &str = "VOICEN_CALL_IPC_CHILD";
const CHILD_URL_VAR: &str = "VOICEN_CALL_IPC_MOCK_URL";
const CHILD_DIR_VAR: &str = "VOICEN_CALL_IPC_DIR";
/// `CREATE_NO_WINDOW` (the child is a test exe).
const NO_WINDOW: u32 = 0x0800_0000;

fn queue_of(app: &tauri::AppHandle<MockRuntime>) -> Arc<PassQueue> {
    app.try_state::<Arc<PassQueue>>()
        .map(|q| Arc::clone(&q))
        .expect("start_calls manages the one PassQueue")
}

/// Waits until nothing is queued or running (a positive wait to the hang bound).
#[track_caller]
fn wait_idle(queue: &Arc<PassQueue>) {
    let queue = Arc::clone(queue);
    assert!(
        timing_support::within_hang(move || queue.wait_idle()).is_some(),
        "HANG: the pass queue did not go idle"
    );
}

/// `meta.json`'s `state` text, `None` while the file cannot be read or parsed.
fn meta_state(dir: &Path) -> Option<String> {
    let bytes = fs::read(dir.join("meta.json")).ok()?;
    let meta: Value = serde_json::from_slice(&bytes).ok()?;
    meta["state"].as_str().map(str::to_string)
}

/// A started call part over a fake credential store, one call recorded and passed (it ends
/// `failed`: no key yet, so the pass reached no server), then the engine settings saved with
/// `base_url` as the API and a key. The recorded folder is left for `plant_ready`.
fn transcribe_ipc(base_url: &str) -> Ipc {
    let source = call_shell_support::WavSource::new();
    let rig = CallRig::bare_with(Arc::new(FakeCredentialStore::new()));
    let clipboard = Arc::new(FakeClipboard::new());
    let folder = Arc::new(FakeFolder::default());
    let save = Arc::new(FakeSave::default());
    rig.start_with(
        source.clone(),
        FakeDisk::with_available(100_000_000_000),
        plain_opener(),
        clipboard.clone(),
        folder.clone(),
        save.clone(),
    );
    let root = rig.dir.path().join("calls");
    let ipc = Ipc {
        rig,
        clipboard,
        folder,
        save,
        root,
    };
    call::request(ipc.handle(), CallRequest::Record(CallSource::Switch));
    assert!(eventually(|| ipc.rig.recording()), "the call did not start");
    source.pump_for(PUMP_MS);
    ipc.rig.stop_call();
    assert!(eventually(|| !ipc.rig.recording()), "the call did not stop");
    let recorded = fs::read_dir(&ipc.root)
        .expect("the calls root")
        .flatten()
        .map(|e| e.path())
        .find(|p| p.is_dir())
        .expect("the recorded folder");
    assert!(
        eventually(|| meta_state(&recorded).as_deref() == Some("failed")),
        "premise: the keyless pass of the recorded call did not end failed"
    );
    wait_idle(&queue_of(ipc.handle()));
    save_api_at(&ipc.rig, base_url, true);
    ipc
}

/// The ready call `READY_ID` made a `failed{network, track system}` call whose mic result is
/// `done` with one `KEPT_MIC` segment and whose system result is `failed`; no transcript.
fn plant_failed_system(ipc: &Ipc) {
    ipc.plant_ready();
    let dir = ipc.root.join(READY_ID);
    let mut meta = json_of(&dir.join("meta.json"));
    meta["state"] = json!("failed");
    meta["failure"] = json!({ "reason": "network", "track": "system" });
    meta["results"] = json!({
        "mic": { "done": { "segments": [{
            "start_ms": 0, "end_ms": 1000, "track": "mic", "speaker": "me",
            "lang": "en", "text": KEPT_MIC, "source": "final"
        }] } },
        "system": { "failed": { "reason": "network" } }
    });
    fs::write(dir.join("meta.json"), meta.to_string()).expect("write the failed meta");
    for name in ["transcript.json", "transcript.md"] {
        let _ = fs::remove_file(dir.join(name));
    }
}

/// The texts of the mic and of the system lines of the valid `transcript.json` of `dir`.
#[track_caller]
fn transcript_texts(dir: &Path) -> (Vec<String>, Vec<String>) {
    let text = fs::read_to_string(dir.join("transcript.json")).expect("transcript.json");
    let t = TranscriptV1::from_json(&text).expect("transcript.json parses");
    t.validate().expect("transcript.json validates");
    let of = |track: &str| -> Vec<String> {
        t.segments
            .iter()
            .filter(|s| s.track == track)
            .map(|s| s.text.clone())
            .collect()
    };
    (of("mic"), of("system"))
}

#[track_caller]
fn assert_queued(answer: &Value, ipc: &Ipc) {
    assert_eq!(answer["state"], json!("queued"), "{answer}");
    assert_eq!(answer["id"], json!(READY_ID), "{answer}");
    assert_eq!(answer["root"], json!(ipc.root_text()), "{answer}");
    assert!(answer.get("failReason").is_none(), "{answer}");
}

fn at(ipc: &Ipc) -> Value {
    json!({ "root": ipc.root_text(), "id": READY_ID })
}

#[test]
fn transcribe_of_a_failed_call_answers_queued_and_re_uploads_only_the_failed_track() {
    // Acceptance 1 (T064, T065): a `failed` call (mic done, system failed{network}) invoked from
    // the `calls` window answers a summary with `state: queued`, root and id echoed and no
    // failReason; once the queue is idle meta.json is `ready`, transcript.json and .md are
    // written, the mic line is the kept one (not re-uploaded) and every system line is the mock's.
    // Bite: an answer that is the meta's state (`failed` / `transcribing`); a command that calls
    // `enqueue` (the meta stays `failed`); a transition that resets the done mic result.
    let _serial = serial();
    let mock = Mock::start(200);
    let ipc = transcribe_ipc(&mock.base_url());
    plant_failed_system(&ipc);
    let window = ipc.open_window(None);
    let dir = ipc.root.join(READY_ID);

    let answer = ok(&window, "calls_transcribe", at(&ipc));
    assert_queued(&answer, &ipc);
    wait_idle(&queue_of(ipc.handle()));

    assert_eq!(json_of(&dir.join("meta.json"))["state"], json!("ready"));
    assert!(dir.join("transcript.md").is_file());
    let (mic, system) = transcript_texts(&dir);
    assert_eq!(
        mic,
        vec![KEPT_MIC.to_string()],
        "the mic track is not re-uploaded"
    );
    assert!(
        !system.is_empty() && system.iter().all(|t| t.contains("hello")),
        "the system track is re-uploaded: {system:?}"
    );
    assert!(!mock.requests().is_empty(), "the pass reached the mock");
}

#[test]
fn transcribe_of_a_ready_call_answers_queued_and_re_uploads_both_tracks() {
    // Acceptance 1 (T064, T065): a `ready` call is queued again: the answer is `queued`, after
    // the pass both tracks carry the mock's text and the old transcript is replaced (none of its
    // lines is left). Bite: a `ready` call that is a no-op Ok; a transition that keeps the old
    // transcript or the old results; an answer of `ready`.
    let _serial = serial();
    let mock = Mock::start(200);
    let ipc = transcribe_ipc(&mock.base_url());
    ipc.plant_ready();
    let window = ipc.open_window(None);
    let dir = ipc.root.join(READY_ID);

    let answer = ok(&window, "calls_transcribe", at(&ipc));
    assert_queued(&answer, &ipc);
    wait_idle(&queue_of(ipc.handle()));

    assert_eq!(json_of(&dir.join("meta.json"))["state"], json!("ready"));
    let (mic, system) = transcript_texts(&dir);
    for (name, texts) in [("mic", mic), ("system", system)] {
        assert!(
            !texts.is_empty() && texts.iter().all(|t| t.contains("hello")),
            "{name} is re-uploaded and the old transcript is gone: {texts:?}"
        );
    }
    assert!(!mock.requests().is_empty(), "the pass reached the mock");
}

#[test]
fn transcribe_of_an_unknown_id_or_a_foreign_root_is_not_found_and_nothing_changes() {
    // Acceptance 1 (failure branch, I1/I2, P-009): a root that settings do not list (a real
    // folder with a call in it), an id outside the grammar, an id that is not there and an empty
    // root answer `notFound`; the stranger's folder and the own call stay byte-identical, the
    // queue never holds the call and the mock sees no request. Bite: a command that joins the
    // wire root as a path; one that queues before the guard (a request, or a meta change).
    let _serial = serial();
    let mock = Mock::start(200);
    let ipc = transcribe_ipc(&mock.base_url());
    ipc.plant_ready();
    let window = ipc.open_window(None);
    let stranger = TempDir::new();
    let foreign_dir = stranger.path().join(READY_ID);
    fs::create_dir(&foreign_dir).expect("stranger call folder");
    fs::write(foreign_dir.join("mic.opus"), b"x").expect("track");
    fs::write(foreign_dir.join("meta.json"), b"{}").expect("meta");
    let foreign_before = snapshot(&foreign_dir);
    let own = ipc.root.join(READY_ID);
    let own_before = snapshot(&own);
    let foreign = wire_root(stranger.path());
    let root = ipc.root_text();

    let cases = [
        (foreign.as_str(), READY_ID),
        (root.as_str(), ".."),
        (root.as_str(), "../calls"),
        (root.as_str(), "2026-10-01_000000"),
        ("", READY_ID),
    ];
    for (r, id) in cases {
        assert_eq!(
            invoke(&window, "calls_transcribe", json!({ "root": r, "id": id })),
            Err(error("notFound")),
            "{r:?} {id:?}"
        );
    }
    let queue = queue_of(ipc.handle());
    wait_idle(&queue);
    assert_eq!(snapshot(&foreign_dir), foreign_before);
    assert_eq!(snapshot(&own), own_before);
    assert_eq!(queue.position(&own), QueuePosition::Absent);
    assert!(
        holds_for_a_while(|| mock.requests().is_empty()),
        "a refused call reached the server: {:?}",
        mock.requests()
    );
}

#[test]
fn transcribe_of_the_recording_call_is_recording_call_and_the_call_goes_on() {
    // Acceptance 1 (failure branch, I2): while this process records the call the command
    // answers `{code: recordingCall}`; its meta.json bytes are unchanged, the queue never holds
    // it and the call is still recording. Bite: `enqueue` instead of `transcribe` (the call is
    // queued); a check after the meta transition; a refusal mapped to `notFound` or Ok.
    let _serial = serial();
    let (ipc, source, id) = recording_ipc();
    let window = ipc.open_window(None);
    let dir = ipc.root.join(&id);
    let meta_before = fs::read(dir.join("meta.json")).expect("meta.json");

    assert_eq!(
        invoke(
            &window,
            "calls_transcribe",
            json!({ "root": ipc.root_text(), "id": id })
        ),
        Err(error("recordingCall"))
    );
    assert_eq!(
        fs::read(dir.join("meta.json")).expect("meta.json"),
        meta_before
    );
    assert_eq!(
        queue_of(ipc.handle()).position(&dir),
        QueuePosition::Absent,
        "the recording call is never queued"
    );
    assert!(ipc.rig.recording(), "the call is still recording");

    source.pump();
    ipc.rig.stop_call();
    assert!(eventually(|| !ipc.rig.recording()), "the call did not stop");
}

#[test]
fn transcribe_of_a_damaged_folder_is_io_failed_and_nothing_is_queued() {
    // Acceptance 1 (failure branch, Q4): a folder with a track and no meta.json is `ioFailed`;
    // the folder is byte-identical, not queued, no request. Bite: a damaged folder queued (a
    // failed pass later), mapped to `notFound`, or swallowed as Ok.
    let _serial = serial();
    let mock = Mock::start(200);
    let ipc = transcribe_ipc(&mock.base_url());
    ipc.plant_damaged();
    let window = ipc.open_window(None);
    let dir = ipc.root.join(DAMAGED_ID);
    let before = snapshot(&dir);

    let refused = invoke(
        &window,
        "calls_transcribe",
        json!({ "root": ipc.root_text(), "id": DAMAGED_ID }),
    );
    assert_eq!(
        refused.as_ref().err().map(|e| e["code"].clone()),
        Some(json!("ioFailed")),
        "{refused:?}"
    );
    assert_eq!(snapshot(&dir), before);
    assert_eq!(queue_of(ipc.handle()).position(&dir), QueuePosition::Absent);
    assert!(
        holds_for_a_while(|| mock.requests().is_empty()),
        "a refused call reached the server"
    );
}

#[test]
fn transcribe_with_an_unwritable_meta_is_io_failed_and_nothing_is_queued() {
    // Acceptance 1 (failure branch, Q4: "a meta that cannot be written is ioFailed and nothing is
    // queued"): a handle open on meta.json with FILE_SHARE_READ only makes the atomic replace of
    // the meta fail; the answer is `ioFailed`, the folder is byte-identical, the call is not in
    // the queue and the mock sees nothing. After the handle is dropped the same call is queued.
    // Bite: a write error swallowed (`let _ =`, Ok with the call queued); a push before the
    // write; an error mapped to `notFound`.
    let _serial = serial();
    let mock = Mock::start(200);
    let ipc = transcribe_ipc(&mock.base_url());
    ipc.plant_ready();
    let window = ipc.open_window(None);
    let dir = ipc.root.join(READY_ID);
    let before = snapshot(&dir);
    let queue = queue_of(ipc.handle());

    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(dir.join("meta.json"))
        .expect("open meta.json without FILE_SHARE_DELETE");
    let refused = invoke(&window, "calls_transcribe", at(&ipc));
    assert_eq!(
        refused.as_ref().err().map(|e| e["code"].clone()),
        Some(json!("ioFailed")),
        "{refused:?}"
    );
    assert_eq!(snapshot(&dir), before, "byte-identical");
    assert_eq!(queue.position(&dir), QueuePosition::Absent);
    assert!(
        holds_for_a_while(|| mock.requests().is_empty()),
        "a refused call reached the server"
    );
    drop(held);

    let answer = ok(&window, "calls_transcribe", at(&ipc));
    assert_queued(&answer, &ipc);
    wait_idle(&queue);
    assert_eq!(json_of(&dir.join("meta.json"))["state"], json!("ready"));
}

#[test]
fn transcribe_of_a_call_already_running_answers_queued_and_runs_one_pass() {
    // Acceptance 1 (I2): the mock holds the first request, so the call is `Running`; a second
    // `calls_transcribe` answers `queued` (not `transcribing`, not an error) and queues nothing
    // more: after the mock is released the queue goes idle with exactly one `ready` pass
    // (`final_finished outcome=ready` once; the keyless pass of the recording ended `failed`).
    // Bite: a command that pushes the folder twice (two passes); an answer taken from the meta
    // (`transcribing`); a no-op that errors.
    let _serial = serial();
    let mock = Mock::held(200);
    let ipc = transcribe_ipc(&mock.base_url());
    ipc.plant_ready();
    let window = ipc.open_window(None);
    let dir = ipc.root.join(READY_ID);
    let queue = queue_of(ipc.handle());

    let first = ok(&window, "calls_transcribe", at(&ipc));
    assert_queued(&first, &ipc);
    assert!(
        eventually(|| !mock.requests().is_empty()),
        "the pass never reached the mock"
    );
    assert_eq!(queue.position(&dir), QueuePosition::Running);

    let second = ok(&window, "calls_transcribe", at(&ipc));
    assert_queued(&second, &ipc);
    mock.release();
    wait_idle(&queue);

    assert_eq!(json_of(&dir.join("meta.json"))["state"], json!("ready"));
    let ready = ["final_finished", "outcome=ready"];
    assert!(
        eventually(|| ipc.rig.count(&ready) == 1),
        "the pass did not finish once: {:?}",
        ipc.rig.lines(&["final_finished"])
    );
    assert!(
        holds_for_a_while(|| ipc.rig.count(&ready) == 1),
        "a second pass ran: {:?}",
        ipc.rig.lines(&["final_finished"])
    );
}

// ---- the pass's own calls://changed (T-291) ------------------------------------------------
//
// Signatures this part assumes (the developer's target; the emits do not exist yet, so the
// counts below are the red):
//
// ```text
// core PassEvents gains one required method  fn changed(&self, dir: &Path)
//   called right after the pass's `transcribing` write, in `conclude` before the notice, and
//   at `ApiPassRunner::run`'s unreadable-meta exit
// shell ShellPassEvents<R: Runtime> holds the AppHandle<R>; `changed(dir)` emits, through
//   `emit_changed`, `calls://changed {root: wire_root(dir.parent()), id}` to the `calls` label
// ```

/// The two listeners of a `calls://changed` test: the `calls` window and the `settings` window
/// (neither of the pass's business), plus the app-wide one.
struct ChangedListeners {
    on_calls: Receiver<Value>,
    on_settings: Receiver<Value>,
    on_app: Receiver<Value>,
    _settings: WebviewWindow<MockRuntime>,
}

/// Subscribes the three listeners of [`ChangedListeners`] to `calls://changed`, before the
/// action under test (F-018).
fn changed_listeners(ipc: &Ipc, window: &WebviewWindow<MockRuntime>) -> ChangedListeners {
    settings_window::open(ipc.handle(), SettingsTab::Engine, None).expect("settings window");
    let settings = ipc
        .handle()
        .get_webview_window(settings_window::LABEL)
        .expect("settings window");
    ChangedListeners {
        on_calls: payloads(window, CHANGED),
        on_settings: payloads(&settings, CHANGED),
        on_app: any_payloads(ipc.handle(), CHANGED),
        _settings: settings,
    }
}

/// Drains the three listeners into `heard` and says whether the `calls` window heard `want`
/// exactly `n` times and `settings` nothing.
fn heard_exactly(l: &ChangedListeners, heard: &mut ChangedHeard, want: &Value, n: usize) -> bool {
    drain(&l.on_calls, &mut heard.calls);
    drain(&l.on_settings, &mut heard.settings);
    drain(&l.on_app, &mut heard.app);
    count_of(&heard.calls, want) == n && heard.settings.is_empty()
}

#[derive(Default)]
struct ChangedHeard {
    calls: Vec<Value>,
    settings: Vec<Value>,
    app: Vec<Value>,
}

#[test]
fn a_pass_emits_one_changed_when_it_starts_and_one_when_it_ends_ready() {
    // Acceptance 1 (T-291): a failed call transcribed from the `calls` window emits exactly two
    // `calls://changed {root, id}`, to the `calls` window only (the `settings` window hears
    // none): one when the pass starts and one when it ends. The page refetches on each emit, so
    // what `calls_get` reads right after an emit is what the row shows: `transcribing` after
    // the first (the pass is parked on the mock's held answer, so this is a state, not a race:
    // the start emit came after the `transcribing` write), `ready` after the second (the end
    // emit came after the last write). Subscribed before `calls_transcribe`, matched on
    // `{root, id}` (F-018); waits on the queue, the meta and the events (F-031). Bite: no start
    // emit (the row stays Queued while the pass runs); no end emit; a start emit before the
    // `transcribing` write (the row reads `queued` here); `app.emit` to every window; two emits
    // at either end.
    let _serial = serial();
    let mock = Mock::held(200);
    let ipc = transcribe_ipc(&mock.base_url());
    plant_failed_system(&ipc);
    let window = ipc.open_window(None);
    let listeners = changed_listeners(&ipc, &window);
    let mut heard = ChangedHeard::default();
    let want = json!({ "root": ipc.root_text(), "id": READY_ID });
    let dir = ipc.root.join(READY_ID);

    assert_queued(&ok(&window, "calls_transcribe", at(&ipc)), &ipc);
    assert!(
        eventually(|| !mock.requests().is_empty()),
        "the pass never reached the mock"
    );
    assert!(
        eventually(|| heard_exactly(&listeners, &mut heard, &want, 1)),
        "no calls://changed {want} while the pass runs; heard {:?}",
        heard.calls
    );
    assert_eq!(
        meta_state(&dir).as_deref(),
        Some("transcribing"),
        "premise: the start emit comes after the transcribing write"
    );
    assert_eq!(
        ok(&window, "calls_get", at(&ipc))["summary"]["state"],
        json!("transcribing"),
        "the row the start emit's refetch reads"
    );
    assert!(
        holds_for_a_while(|| heard_exactly(&listeners, &mut heard, &want, 1)),
        "while the pass runs: calls heard {:?}, settings heard {:?}: want {want} once",
        heard.calls,
        heard.settings
    );

    mock.release();
    assert!(
        eventually(|| {
            drain(&listeners.on_calls, &mut heard.calls);
            count_of(&heard.calls, &want) >= 2
        }),
        "no calls://changed {want} at the pass end; heard {:?}",
        heard.calls
    );
    let detail = ok(&window, "calls_get", at(&ipc));
    assert_eq!(
        detail["summary"]["state"],
        json!("ready"),
        "the row the end emit's refetch reads: {detail}"
    );
    assert!(detail["summary"].get("failReason").is_none(), "{detail}");
    wait_idle(&queue_of(ipc.handle()));
    assert!(
        holds_for_a_while(|| heard_exactly(&listeners, &mut heard, &want, 2)),
        "after the pass: calls heard {:?}, settings heard {:?}: want {want} twice and nothing \
         for settings",
        heard.calls,
        heard.settings
    );
    assert_eq!(
        heard.app,
        vec![want.clone(), want],
        "the app-wide listener hears exactly the two emits"
    );
}

#[test]
fn a_pass_that_fails_still_emits_its_end_changed_and_the_row_then_reads_failed_with_its_reason() {
    // Acceptance 2 (T-291, failure branch): the mock answers 500, so the pass fails; the two
    // emits are there all the same, to the `calls` window only, and `calls_get` right after the
    // second reads `failed` with its reason (`provider`: a server error is the provider's).
    // Bite: no end emit for a failed pass; the end emit before `write_failed` (the row would
    // read `transcribing`); the notice or the emit to every window.
    let _serial = serial();
    let mock = Mock::start(500);
    let ipc = transcribe_ipc(&mock.base_url());
    plant_failed_system(&ipc);
    let window = ipc.open_window(None);
    let listeners = changed_listeners(&ipc, &window);
    let mut heard = ChangedHeard::default();
    let want = json!({ "root": ipc.root_text(), "id": READY_ID });

    assert_queued(&ok(&window, "calls_transcribe", at(&ipc)), &ipc);
    assert!(
        eventually(|| {
            drain(&listeners.on_calls, &mut heard.calls);
            count_of(&heard.calls, &want) >= 2
        }),
        "no two calls://changed {want} around the failed pass; heard {:?}",
        heard.calls
    );
    let detail = ok(&window, "calls_get", at(&ipc));
    assert_eq!(
        detail["summary"]["state"],
        json!("failed"),
        "the row the end emit's refetch reads: {detail}"
    );
    assert_eq!(
        detail["summary"]["failReason"],
        json!("provider"),
        "with its reason: {detail}"
    );
    assert!(!mock.requests().is_empty(), "the pass reached the mock");
    wait_idle(&queue_of(ipc.handle()));
    assert!(
        holds_for_a_while(|| heard_exactly(&listeners, &mut heard, &want, 2)),
        "calls heard {:?}, settings heard {:?}: want {want} twice and nothing for settings",
        heard.calls,
        heard.settings
    );
    assert_eq!(
        heard.app,
        vec![want.clone(), want],
        "the app-wide listener hears exactly the two emits"
    );
}

// ---- the relaunch of a pass cut while `transcribing` (FR-028) -----------------------------------

/// The child entry. In a normal run (`CHILD_MODE_VAR` unset, also under `--ignored`) it returns at
/// once. As a child: an app over its own data dir with a keyed call part and a planted ready call,
/// `calls_transcribe` invoked against the parent's mock, then it writes `root.txt` (its calls
/// root) and waits to be killed, like `call_lifecycle.rs::lifecycle_child`.
#[test]
#[ignore = "child entry of the T-147 relaunch test: run by it, with VOICEN_CALL_IPC_CHILD set"]
fn transcribe_child() {
    let (Some(mode), Some(url), Some(dir)) = (
        std::env::var_os(CHILD_MODE_VAR),
        std::env::var(CHILD_URL_VAR).ok(),
        std::env::var_os(CHILD_DIR_VAR),
    ) else {
        return;
    };
    assert_eq!(mode.to_str(), Some("transcribe"), "unknown child mode");
    let dir = PathBuf::from(dir);
    let ipc = transcribe_ipc(&url);
    ipc.plant_ready();
    let window = ipc.open_window(None);
    let answer = ok(&window, "calls_transcribe", at(&ipc));
    assert_queued(&answer, &ipc);
    fs::write(dir.join("root.tmp"), ipc.root.to_string_lossy().as_bytes()).expect("root.tmp");
    fs::rename(dir.join("root.tmp"), dir.join("root.txt")).expect("root.txt");
    // Until the parent kills this process; bounded by the hang bound.
    let _ = eventually(|| false);
}

/// Kills and reaps the child when dropped, whatever the test did.
struct Child(std::process::Child);

impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_pass_cut_while_transcribing_runs_again_once_after_relaunch_and_ends_ready() {
    // Acceptance 2 (failure branch, FR-028, I3; T064): a child process starts the call part, plants
    // a ready call, invokes `calls_transcribe` against this test's mock, which holds the request,
    // and is killed (TerminateProcess stands for tao's `process::exit`: no Drop runs, #307) while
    // its meta is `transcribing`. Premise: meta `transcribing`, no transcript. A fresh in-process
    // start over the leftover folder (the child's folder moved into the new rig's calls root; a
    // `CallRig` owns its data dir) runs the start-up recovery once: the pass reaches the mock again
    // and ends meta `ready` with a valid transcript.json and exactly one `final_finished`.
    // Bite: no `calls_transcribe` (the child's invoke is refused, no `root.txt`); a command that
    // never reaches `transcribing` or writes it after the push; a recovery that drops a
    // `transcribing` leftover or queues it twice (two `final_finished`).
    use std::os::windows::process::CommandExt;

    let _serial = serial();
    let mock = Mock::held(200);
    let handshake = TempDir::new();
    let child_log = handshake.path().join("child.log");
    let log = fs::File::create(&child_log).expect("child.log");
    let exe = std::env::current_exe().expect("this test exe's path");
    let mut command = std::process::Command::new(exe);
    command
        .args([
            "transcribe_child",
            "--exact",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_MODE_VAR, "transcribe")
        .env(CHILD_URL_VAR, mock.base_url())
        .env(CHILD_DIR_VAR, handshake.path())
        .stdin(std::process::Stdio::null())
        .stdout(log.try_clone().expect("child.log handle"))
        .stderr(log)
        .creation_flags(NO_WINDOW);
    let mut child = Child(command.spawn().expect("spawn the T-147 child"));

    let root_file = handshake.path().join("root.txt");
    let reached =
        eventually(|| root_file.is_file() || matches!(child.0.try_wait(), Ok(Some(_)) | Err(_)));
    let child_output = || fs::read_to_string(&child_log).unwrap_or_default();
    assert!(
        reached && root_file.is_file(),
        "the child did not get to its call: {}",
        child_output()
    );
    let leftover = PathBuf::from(fs::read_to_string(&root_file).expect("root.txt")).join(READY_ID);
    assert!(
        eventually(|| {
            !mock.requests().is_empty() && meta_state(&leftover).as_deref() == Some("transcribing")
        }),
        "premise: the child's pass never reached the mock as `transcribing`: {}",
        child_output()
    );
    child.0.kill().expect("kill the child");
    let _ = child.0.wait();
    assert_eq!(
        meta_state(&leftover).as_deref(),
        Some("transcribing"),
        "premise: the cut pass leaves `transcribing`"
    );
    assert!(
        !leftover.join("transcript.json").exists(),
        "premise: no transcript before the restart"
    );

    // The relaunch: a fresh app whose calls root holds the leftover, the key and the mock saved
    // before the start (the start-up recovery queues the folder at once).
    let rig = CallRig::bare_with(Arc::new(FakeCredentialStore::new()));
    save_api_at(&rig, &mock.base_url(), true);
    let dir = rig.dir.path().join("calls").join(READY_ID);
    fs::create_dir_all(&dir).expect("the leftover's new folder");
    for entry in fs::read_dir(&leftover).expect("the leftover").flatten() {
        fs::copy(entry.path(), dir.join(entry.file_name())).expect("copy the leftover's file");
    }
    assert_eq!(meta_state(&dir).as_deref(), Some("transcribing"));
    let before = mock.requests().len();
    mock.release();
    rig.start(
        call_shell_support::WavSource::new(),
        FakeDisk::with_available(100_000_000_000),
        plain_opener(),
    );

    assert!(
        eventually(|| mock.requests().len() > before),
        "the restarted pass never reached the mock"
    );
    wait_idle(&queue_of(rig.handle()));
    assert_eq!(meta_state(&dir).as_deref(), Some("ready"));
    let (mic, system) = transcript_texts(&dir);
    assert!(
        !mic.is_empty() && !system.is_empty(),
        "both tracks are transcribed: {mic:?} {system:?}"
    );
    let finished = ["final_finished"];
    assert!(
        eventually(|| rig.count(&finished) == 1),
        "the pass did not finish once: {:?}",
        rig.lines(&finished)
    );
    assert!(
        holds_for_a_while(|| rig.count(&finished) == 1),
        "the cut pass ran more than once: {:?}",
        rig.lines(&finished)
    );
}
