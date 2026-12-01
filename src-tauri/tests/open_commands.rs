//! T-187 (decisions #323; spec 006 contracts/ipc.md, tasks T014 remainder): the three About
//! open commands `open_logs_folder`, `open_third_party_notices`, `open_project_page`, over the
//! shell's app wiring (`build_app`, mock runtime) with fake openers installed the way
//! `run()` installs the real ones, and the real Win32 adapter's failure branches. Windows CI
//! only (decision #5): none of this runs on the Linux dev host, so the first observation is
//! the `ci.yml` run on `wip/T-187` after the implement stage.
//!
//! The guarantees (docs/tasks/T-187.md Acceptance 3 and 4, invariants I1-I3):
//! - `open_logs_folder` runs the one `logs_folder` open (create the dir, check it is a
//!   directory, the `FolderOpener` port) off the calling thread, resolves `null`, writes
//!   exactly one `logs_folder_failed [os_code=N]` line per failure and returns
//!   `OpenError {code:"cannot_open", reason:<logs_reason.* id>}`; it shows no overlay and no
//!   toast (the tray keeps its #274 notice: tests/tray.rs, tests/feedback.rs).
//! - `open_third_party_notices` hands the opener exactly
//!   `<resource_dir>/THIRD-PARTY-NOTICES.txt`; `open_project_page` exactly
//!   `voicen_core::build_info::PROJECT_URL`. A failure returns `OpenError` with an
//!   `open_reason.*` id and writes one `notices_open_failed` / `project_page_open_failed` line
//!   with the OS code only (never a path, URL or OS text).
//! - Each command takes no argument: extra arguments change nothing.
//! - The real adapter refuses, before the shell, a missing file (code 2), a directory, a file
//!   that is not `.txt` and a URL that is not `https://`.
//!
//! The seam these tests pin (the skeleton in `src/open_commands.rs` and `src/win/shell_open.rs`
//! has the signatures with `todo!()` bodies, so this file type-checks and fails at run time):
//!
//! ```text
//! voicen_lib::open_commands::TargetOpener: Send + Sync {
//!     fn open_file(&self, file: &Path) -> io::Result<()>;
//!     fn open_url(&self, url: &str) -> io::Result<()>;
//! }
//! voicen_lib::open_commands::install(app, resource_dir: PathBuf, opener: Arc<dyn TargetOpener>)
//! voicen_lib::open_commands::{open_logs_folder, open_third_party_notices, open_project_page}
//!     (each `#[tauri::command(async)]`, registered by `build_app`, installed from `run()` only)
//! voicen_lib::win::shell_open::ShellTargetOpener: TargetOpener   // the Win32 adapter
//!     // every refusal before the shell is `Err` with Win32 code 87 (ERROR_INVALID_PARAMETER),
//!     // a missing file is code 2 (ERROR_FILE_NOT_FOUND)
//! ```
//!
//! The adapter's success path (a viewer or a browser actually opens) is not run in CI, as for
//! `ShellOpener` (T-071, F-006): it would open a window on the runner.
//!
//! The clock is read only through `timing_support`; every wait is a state wait.
#![cfg(windows)]

mod timing_support;
mod win32_support;

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::{self, ThreadId};

use serde_json::{json, Value};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{get_ipc_response, MockRuntime};
use tauri::webview::InvokeRequest;
use tauri::{Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use voicen_core::build_info::PROJECT_URL;
use voicen_core::dictation::{DictationSession, SessionDeps};
use voicen_core::events::RecordingObserver;
use voicen_core::pipeline::PipelineDeps;
use voicen_core::platform::{
    FakeAudioSource, FakeCancelKey, FakeClipboard, FakeIndicator, FakeNotifier, FakePaster,
    FakeShellRequests, FakeTempAudioStore,
};
use voicen_core::post_process::PassThrough;
use voicen_core::settings::EngineKind;
use voicen_core::test_support::TempDir;
use voicen_core::vad::{EnergyDetector, SpeechDetector, SpeechGate};
use voicen_lib::logs_folder::{self, FolderOpener};
use voicen_lib::open_commands::{self, TargetOpener};
use voicen_lib::win::shell_open::ShellTargetOpener;
use win32_support::{eventually, holds_for, lock, serial, AppRig, SETTLE};

/// The notices file name inside the install (resource) directory.
const NOTICES: &str = "THIRD-PARTY-NOTICES.txt";

// ---- fakes ---------------------------------------------------------------------

/// One call of a fake opener.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Call {
    /// A folder: the path, whether it was a directory at the call.
    Folder(PathBuf, bool),
    /// A file: the path, whether it existed at the call.
    File(PathBuf, bool),
    Url(String),
}

/// Fake of both ports. Each call takes the next scripted answer (`None` = Ok, `Some(code)` =
/// `Err(from_raw_os_error(code))`); with the script empty it succeeds. A scripted failure
/// fails exactly one call.
#[derive(Default)]
struct FakeOpener {
    calls: Mutex<Vec<Call>>,
    threads: Mutex<Vec<ThreadId>>,
    script: Mutex<VecDeque<Option<i32>>>,
}

impl FakeOpener {
    fn failing(codes: &[i32]) -> Arc<FakeOpener> {
        let opener = FakeOpener::default();
        lock(&opener.script).extend(codes.iter().map(|c| Some(*c)));
        Arc::new(opener)
    }

    fn calls(&self) -> Vec<Call> {
        lock(&self.calls).clone()
    }

    fn threads(&self) -> Vec<ThreadId> {
        lock(&self.threads).clone()
    }

    fn record(&self, call: Call) -> io::Result<()> {
        lock(&self.calls).push(call);
        lock(&self.threads).push(thread::current().id());
        match lock(&self.script).pop_front().flatten() {
            Some(code) => Err(io::Error::from_raw_os_error(code)),
            None => Ok(()),
        }
    }
}

impl FolderOpener for FakeOpener {
    fn open(&self, dir: &Path) -> io::Result<()> {
        self.record(Call::Folder(dir.to_path_buf(), dir.is_dir()))
    }
}

impl TargetOpener for FakeOpener {
    fn open_file(&self, file: &Path) -> io::Result<()> {
        self.record(Call::File(file.to_path_buf(), file.is_file()))
    }

    fn open_url(&self, url: &str) -> io::Result<()> {
        self.record(Call::Url(url.to_string()))
    }
}

// ---- the rig -------------------------------------------------------------------

/// The app as `run()` builds it over a temp dir, a dictation session over fake ports (so a
/// session notice, overlay or toast, would be seen), the logs folder and the target opener
/// installed over fakes, and a window labelled `settings` to invoke from.
struct Rig {
    rig: AppRig,
    window: WebviewWindow<MockRuntime>,
    folder: Arc<FakeOpener>,
    target: Arc<FakeOpener>,
    indicator: Arc<FakeIndicator>,
    notifier: Arc<FakeNotifier>,
    /// The logs folder the command opens (not yet created).
    logs_target: PathBuf,
    /// The resource (install) directory the notices file lies in.
    resources: PathBuf,
}

impl Rig {
    /// `folder` / `target`: the codes the next calls fail with (one each).
    fn new(folder: &[i32], target: &[i32]) -> Rig {
        let rig = AppRig::new(EngineKind::Api);
        let indicator = Arc::new(FakeIndicator::new());
        let notifier = Arc::new(FakeNotifier::new());
        let session = DictationSession::start(SessionDeps {
            pipeline: PipelineDeps {
                gate: SpeechGate::new(
                    Ok(Box::new(EnergyDetector::new()) as Box<dyn SpeechDetector>),
                    EnergyDetector::new(),
                ),
                credentials: Arc::clone(&rig.creds),
                clipboard: Arc::new(FakeClipboard::new()),
                paster: Arc::new(FakePaster::new()),
                temp_audio: Arc::new(FakeTempAudioStore::new()),
                observer: Arc::new(RecordingObserver::new()),
                post_processor: Arc::new(PassThrough),
                transcript_sink: Arc::new(voicen_core::pipeline::DiscardTranscripts),
            },
            engine_factory: None,
            builtin: None,
            audio: Arc::new(FakeAudioSource::new()),
            indicator: indicator.clone(),
            requests: Arc::new(FakeShellRequests::new()),
            settings: Arc::clone(&rig.service),
            cancel_key: Arc::new(FakeCancelKey::new()),
            notifier: notifier.clone(),
        })
        .expect("the session starts");
        rig.app.manage(Arc::new(session));

        let folder = FakeOpener::failing(folder);
        let target = FakeOpener::failing(target);
        let logs_target = rig.dir.path().join("deleted").join("logs");
        let resources = rig.dir.path().join("resources");
        std::fs::create_dir_all(&resources).expect("the resource dir");
        logs_folder::install(rig.app.handle(), logs_target.clone(), folder.clone());
        open_commands::install(rig.app.handle(), resources.clone(), target.clone());
        let window =
            WebviewWindowBuilder::new(&rig.app, "settings", WebviewUrl::App("settings".into()))
                .build()
                .expect("mock webview builds");
        Rig {
            rig,
            window,
            folder,
            target,
            indicator,
            notifier,
            logs_target,
            resources,
        }
    }

    fn notices_file(&self) -> PathBuf {
        self.resources.join(NOTICES)
    }

    fn write_notices(&self) {
        std::fs::write(self.notices_file(), b"third-party notices, fake").expect("notices file");
    }

    fn invoke(&self, cmd: &str, args: Value) -> Result<Value, Value> {
        get_ipc_response(
            &self.window,
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: self.window.url().expect("window url"),
                body: InvokeBody::Json(args),
                headers: Default::default(),
                invoke_key: tauri::test::INVOKE_KEY.to_string(),
            },
        )
        .map(|body| body.deserialize::<Value>().expect("response is JSON"))
    }

    /// The `warning kind=<kind>` lines of the app's log.
    fn lines(&self, kind: &str) -> Vec<String> {
        let want = format!("kind={kind}");
        self.rig
            .log_lines()
            .into_iter()
            .filter(|l| l.split_whitespace().any(|w| w == want))
            .collect()
    }

    /// Every open-failure line of the three kinds.
    fn all_failure_lines(&self) -> usize {
        [
            "logs_folder_failed",
            "notices_open_failed",
            "project_page_open_failed",
        ]
        .iter()
        .map(|k| self.lines(k).len())
        .sum()
    }

    /// True while neither an overlay message nor a toast offer came from the session.
    fn no_session_notice(&self) -> bool {
        self.notifier.calls().is_empty()
            && !self
                .indicator
                .overlays()
                .iter()
                .any(|o| matches!(o, voicen_core::recording::OverlayState::Message { .. }))
    }

    /// Waits for `n` lines of `kind`, then checks no more come within [`SETTLE`].
    #[track_caller]
    fn exactly(&self, kind: &str, n: usize) -> Vec<String> {
        assert!(
            eventually(|| self.lines(kind).len() >= n),
            "fewer than {n} `{kind}` lines: {:?}",
            self.lines(kind)
        );
        assert!(
            holds_for(SETTLE, || self.lines(kind).len() == n),
            "not exactly {n} `{kind}` lines: {:?}",
            self.lines(kind)
        );
        self.lines(kind)
    }
}

/// The words of a log line after its timestamp and level.
fn words(line: &str) -> Vec<&str> {
    line.split_whitespace().skip(2).collect()
}

fn cannot_open(reason: &str) -> Value {
    json!({ "code": "cannot_open", "reason": reason })
}

/// A line holds the kind and the OS code only: nothing of the temp dir, a path, a URL.
#[track_caller]
fn assert_clean(rig: &Rig, line: &str) {
    let tmp = rig
        .rig
        .dir
        .path()
        .file_name()
        .and_then(|n| n.to_str())
        .expect("the temp dir has a name")
        .to_string();
    for banned in [
        tmp.as_str(),
        "https",
        "http",
        "github",
        "voicen/",
        "\\",
        "THIRD-PARTY",
    ] {
        assert!(!line.contains(banned), "`{banned}` is in {line:?}");
    }
}

// ---- open_logs_folder ----------------------------------------------------------

#[test]
fn open_logs_folder_creates_the_dir_opens_it_once_off_the_calling_thread_and_resolves_null() {
    // I1, pass branch: the command creates the missing installed dir (two levels), hands exactly
    // it to the FolderOpener port once, as a directory, on a thread that is not the caller's
    // (`#[tauri::command(async)]`), resolves `null`, writes no failure line and shows no notice.
    // Bite: the command not registered (not found), the opener called on the calling thread
    // (sync command), no `create_dir_all`, another path handed over, a warning or a session
    // notice on success, a result other than null.
    let _serial = serial();
    let rig = Rig::new(&[], &[]);
    assert!(
        !rig.logs_target.exists(),
        "premise: the logs dir is missing"
    );

    let answer = rig.invoke("open_logs_folder", json!({}));

    assert_eq!(answer, Ok(Value::Null));
    assert_eq!(
        rig.folder.calls(),
        vec![Call::Folder(rig.logs_target.clone(), true)]
    );
    assert!(rig.logs_target.is_dir());
    assert_ne!(
        rig.folder.threads(),
        vec![thread::current().id()],
        "ran on the caller"
    );
    assert!(
        holds_for(SETTLE, || rig.all_failure_lines() == 0
            && rig.no_session_notice()),
        "a success wrote a line or showed a notice"
    );
    assert!(rig.target.calls().is_empty(), "the target opener was used");
}

#[test]
fn a_failing_folder_opener_returns_the_logs_reason_writes_one_line_and_shows_no_notice() {
    // Acceptance 3 (failure branch): the opener fails with OS code 5 (one call): the command
    // returns `OpenError {cannot_open, logs_reason.permission_denied}` (the id of
    // LogsUnwritableReason::of, never OS text), exactly one `warning kind=logs_folder_failed
    // os_code=5` line with nothing else in it, and no overlay and no toast (the tray's #274
    // notice is not raised by the command). A second call that succeeds adds no line.
    // Bite: the error swallowed (Ok), the `?` of the open turned into a default, a second map
    // in the shell (another reason id), the line written twice (command and `open`), no line,
    // the session notice raised as the tray does (overlay or toast seen), a "failed once"
    // latch.
    let _serial = serial();
    let rig = Rig::new(&[5], &[]);

    let answer = rig.invoke("open_logs_folder", json!({}));

    assert_eq!(answer, Err(cannot_open("logs_reason.permission_denied")));
    let lines = rig.exactly("logs_folder_failed", 1);
    assert_eq!(
        words(&lines[0]),
        vec!["warning", "kind=logs_folder_failed", "os_code=5"],
        "{:?}",
        lines[0]
    );
    assert_clean(&rig, &lines[0]);
    assert!(
        rig.no_session_notice(),
        "the command showed a session notice"
    );
    assert!(
        holds_for(SETTLE, || rig.no_session_notice()),
        "a session notice came late"
    );

    assert_eq!(rig.invoke("open_logs_folder", json!({})), Ok(Value::Null));
    assert_eq!(
        rig.folder.calls().len(),
        2,
        "a second click did not reach the opener"
    );
    assert!(
        holds_for(SETTLE, || rig.lines("logs_folder_failed").len() == 1),
        "a successful second open added a line"
    );
}

#[test]
fn a_file_at_the_logs_path_is_never_opened_and_the_reason_is_not_a_directory() {
    // I1: when the logs path is a file the command creates nothing, never calls the opener
    // (verb "open" on a file would run it), returns `logs_reason.not_a_directory` and writes
    // one `logs_folder_failed` line (an os_code if the OS gave one, nothing else); the file is
    // left as it was. Bite: the create error ignored and no is_dir check, the reason taken from
    // the error kind alone, the file replaced, no line or two lines.
    let _serial = serial();
    let rig = Rig::new(&[], &[]);
    let parent = rig.logs_target.parent().expect("parent").to_path_buf();
    std::fs::create_dir_all(&parent).expect("parent dir");
    std::fs::write(&rig.logs_target, b"not a folder").expect("a file at the logs path");

    let answer = rig.invoke("open_logs_folder", json!({}));

    assert_eq!(answer, Err(cannot_open("logs_reason.not_a_directory")));
    assert!(rig.folder.calls().is_empty(), "{:?}", rig.folder.calls());
    let lines = rig.exactly("logs_folder_failed", 1);
    let w = words(&lines[0]);
    assert_eq!(
        w.get(..2),
        Some(&["warning", "kind=logs_folder_failed"][..])
    );
    assert!(
        w.len() == 2
            || (w.len() == 3
                && w[2]
                    .strip_prefix("os_code=")
                    .is_some_and(|c| c.parse::<i32>().is_ok())),
        "only kind and os_code may follow `warning`: {:?}",
        lines[0]
    );
    assert_eq!(
        std::fs::read(&rig.logs_target).ok().as_deref(),
        Some(&b"not a folder"[..]),
        "the file at the logs path was changed"
    );
    assert!(rig.no_session_notice());
}

// ---- open_third_party_notices --------------------------------------------------

#[test]
fn open_third_party_notices_opens_the_resource_dir_file_and_resolves_null() {
    // I2, pass branch: the opener gets exactly `<resource_dir>/THIRD-PARTY-NOTICES.txt` (an
    // existing file), once, off the calling thread; the command resolves `null`; no line, no
    // session notice, no other opener call. The command takes no argument: a `path` and a `url`
    // in the invoke args change nothing. Bite: another file or dir handed over (the exe dir, the
    // data dir, the logs dir), a path taken from the args, the opener called inline, a line on
    // success.
    let _serial = serial();
    let rig = Rig::new(&[], &[]);
    rig.write_notices();

    let args = json!({ "path": "C:\\Windows\\notepad.exe", "url": "https://example.com/" });
    let answer = rig.invoke("open_third_party_notices", args);

    assert_eq!(answer, Ok(Value::Null));
    assert_eq!(
        rig.target.calls(),
        vec![Call::File(rig.notices_file(), true)]
    );
    assert_ne!(
        rig.target.threads(),
        vec![thread::current().id()],
        "ran on the caller"
    );
    assert!(
        holds_for(SETTLE, || rig.all_failure_lines() == 0
            && rig.no_session_notice()),
        "a success wrote a line or showed a notice"
    );
    assert!(rig.folder.calls().is_empty());
}

#[test]
fn a_missing_notices_file_returns_not_found_writes_one_line_and_never_calls_the_opener() {
    // Acceptance 4 (failure branch): no file in the resource dir: `OpenError {cannot_open,
    // open_reason.not_found}`, exactly one `notices_open_failed` line (kind and optionally the
    // OS code, no path), the opener never called (the command checks the file itself, so the
    // shell is not asked), no other kind of line, no session notice. Bite: the error swallowed,
    // the opener called with the missing path, `logs_reason.*` reused, the line of another kind
    // (`logs_folder_failed`, `project_page_open_failed`), a path in the line, two lines.
    let _serial = serial();
    let rig = Rig::new(&[], &[]);
    assert!(!rig.notices_file().exists(), "premise: no notices file");

    let answer = rig.invoke("open_third_party_notices", json!({}));

    assert_eq!(answer, Err(cannot_open("open_reason.not_found")));
    assert!(rig.target.calls().is_empty(), "{:?}", rig.target.calls());
    let lines = rig.exactly("notices_open_failed", 1);
    let w = words(&lines[0]);
    assert_eq!(
        w.get(..2),
        Some(&["warning", "kind=notices_open_failed"][..]),
        "{lines:?}"
    );
    assert!(
        w.len() == 2
            || (w.len() == 3
                && w[2]
                    .strip_prefix("os_code=")
                    .is_some_and(|c| c.parse::<i32>().is_ok())),
        "{:?}",
        lines[0]
    );
    assert_clean(&rig, &lines[0]);
    assert_eq!(
        rig.all_failure_lines(),
        1,
        "another kind of line was written"
    );
    assert!(rig.no_session_notice());
}

#[test]
fn a_failing_notices_opener_maps_the_os_code_to_an_open_reason_and_logs_one_line_each() {
    // I3: the file exists, the opener fails once per call with 1155 (no association), 5 (access
    // denied) and 1234 (anything else): the reasons are `open_reason.no_app`,
    // `open_reason.access_denied`, `open_reason.other`, each failure writes exactly one
    // `notices_open_failed os_code=<code>` line (the code only, no OS text, no path), and the
    // file is untouched. Bite: the error swallowed at the opener call (Ok), one reason for all,
    // the code dropped or the HRESULT logged, `logs_reason.*` reused, a line per layer.
    let _serial = serial();
    let rig = Rig::new(&[], &[1155, 5, 1234]);
    rig.write_notices();

    for (n, (code, reason)) in [
        (1155, "open_reason.no_app"),
        (5, "open_reason.access_denied"),
        (1234, "open_reason.other"),
    ]
    .into_iter()
    .enumerate()
    {
        let answer = rig.invoke("open_third_party_notices", json!({}));
        assert_eq!(answer, Err(cannot_open(reason)), "code {code}");
        let lines = rig.exactly("notices_open_failed", n + 1);
        assert_eq!(
            words(&lines[n]),
            vec![
                "warning",
                "kind=notices_open_failed",
                &format!("os_code={code}")
            ],
            "{:?}",
            lines[n]
        );
        assert_clean(&rig, &lines[n]);
    }
    assert_eq!(rig.target.calls().len(), 3);
    assert_eq!(rig.all_failure_lines(), 3);
    assert!(rig.no_session_notice());
    assert_eq!(
        std::fs::read(rig.notices_file()).ok().as_deref(),
        Some(&b"third-party notices, fake"[..])
    );
}

// ---- open_project_page ---------------------------------------------------------

#[test]
fn open_project_page_opens_exactly_the_project_url_and_resolves_null() {
    // I2, pass branch: the opener gets exactly `PROJECT_URL`, once, off the calling thread; the
    // command resolves `null`; no line, no session notice. Extra invoke args (a `url`) change
    // nothing: the target is fixed in Rust. Bite: a URL taken from the args, another URL
    // (a query appended, http), the opener called inline, a line on success.
    let _serial = serial();
    let rig = Rig::new(&[], &[]);

    let answer = rig.invoke(
        "open_project_page",
        json!({ "url": "https://example.com/phish", "path": "C:\\Windows\\notepad.exe" }),
    );

    assert_eq!(answer, Ok(Value::Null));
    assert_eq!(rig.target.calls(), vec![Call::Url(PROJECT_URL.to_string())]);
    assert_ne!(
        rig.target.threads(),
        vec![thread::current().id()],
        "ran on the caller"
    );
    assert!(
        holds_for(SETTLE, || rig.all_failure_lines() == 0
            && rig.no_session_notice()),
        "a success wrote a line or showed a notice"
    );
    assert!(rig.folder.calls().is_empty());
}

#[test]
fn a_failing_url_opener_returns_an_open_reason_and_one_line_without_url_or_host() {
    // Acceptance 4 (failure branch): the URL opener fails once with 5: `OpenError {cannot_open,
    // open_reason.access_denied}` and exactly one `warning kind=project_page_open_failed
    // os_code=5` line, which holds no `https`, no host, no path; no other kind of line, no
    // session notice. A failure with 1155 gives `open_reason.no_app`. Bite: the error swallowed,
    // the URL (or its host) put in the line, the kind of the notices or the logs line, a second
    // line, `logs_reason.*` reused.
    let _serial = serial();
    let rig = Rig::new(&[], &[5, 1155]);

    let answer = rig.invoke("open_project_page", json!({}));

    assert_eq!(answer, Err(cannot_open("open_reason.access_denied")));
    let lines = rig.exactly("project_page_open_failed", 1);
    assert_eq!(
        words(&lines[0]),
        vec!["warning", "kind=project_page_open_failed", "os_code=5"],
        "{:?}",
        lines[0]
    );
    assert_clean(&rig, &lines[0]);
    assert_eq!(rig.all_failure_lines(), 1);
    assert!(rig.no_session_notice());

    assert_eq!(
        rig.invoke("open_project_page", json!({})),
        Err(cannot_open("open_reason.no_app"))
    );
    let lines = rig.exactly("project_page_open_failed", 2);
    assert_eq!(
        words(&lines[1]),
        vec!["warning", "kind=project_page_open_failed", "os_code=1155"]
    );
}

#[test]
fn with_no_opener_installed_every_command_fails_with_open_error_and_calls_nothing() {
    // I2: on an app where `run()` installed nothing (the ACL tests' apps), each of the three
    // answers `OpenError {code:"cannot_open", reason}` (never a value, never a panic, nothing
    // launched). Bite: Ok(null) with nothing installed, a panic on the missing state, a real
    // opener created on demand.
    let _serial = serial();
    let rig = AppRig::new(EngineKind::Api);
    let window =
        WebviewWindowBuilder::new(&rig.app, "settings", WebviewUrl::App("settings".into()))
            .build()
            .expect("mock webview builds");
    for cmd in [
        "open_logs_folder",
        "open_third_party_notices",
        "open_project_page",
    ] {
        let rejection = get_ipc_response(
            &window,
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: window.url().expect("window url"),
                body: InvokeBody::Json(json!({})),
                headers: Default::default(),
                invoke_key: tauri::test::INVOKE_KEY.to_string(),
            },
        )
        .map(|body| body.deserialize::<Value>().expect("response is JSON"))
        .expect_err(&format!("{cmd} succeeded with no opener installed"));
        assert_eq!(
            rejection.get("code"),
            Some(&json!("cannot_open")),
            "{cmd}: {rejection}"
        );
        assert!(
            rejection.get("reason").is_some_and(Value::is_string),
            "{cmd}: {rejection}"
        );
    }
}

// ---- the real adapter, failure branches only (no window opens) -----------------

/// Runs `f` on its own thread and returns its result, or panics when the adapter does not
/// return (a shell dialog or a window it opened would hang here).
fn bounded<T: Send + 'static>(what: &str, f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(timing_support::HANG)
        .unwrap_or_else(|_| panic!("ShellTargetOpener did not return for {what} (a shell dialog?)"))
}

const INVALID_PARAMETER: i32 = windows::Win32::Foundation::ERROR_INVALID_PARAMETER.0 as i32;

#[test]
fn the_shell_target_opener_refuses_a_missing_file_with_code_2_and_no_window() {
    // I3: a missing `.txt` is `Err` with Win32 code 2 (ERROR_FILE_NOT_FOUND) and no dialog
    // (FLAG_NO_UI); nothing is created. Bite: Ok for a missing path, the HRESULT or a
    // ShellExecute instance code as the os code, FLAG_NO_UI left out, the file created.
    let _serial = serial();
    let dir = TempDir::new();
    let missing = dir.path().join("missing.txt");
    let path = missing.clone();

    let result = bounded("a missing file", move || ShellTargetOpener.open_file(&path));

    let err = result.expect_err("ShellTargetOpener opened a missing file");
    assert_eq!(err.raw_os_error(), Some(2), "{err:?}");
    assert!(!missing.exists(), "the adapter created the file");
}

#[test]
fn the_shell_target_opener_refuses_a_directory_and_a_non_txt_file_before_the_shell() {
    // I3: verb "open" on a directory opens Explorer and on a file runs it, so the file call
    // takes only an existing `.txt`: a directory and a file with another extension (one no
    // handler is registered for, so past the guard the shell reports 1155 or hangs on a
    // dialog) are `Err` with ERROR_INVALID_PARAMETER (87) before any shell call, and the file
    // is untouched. Bite: the `.txt` / is_file guard removed (the directory opens a window
    // here, the file gets 1155), the extension compared case-sensitively against `.TXT` only,
    // a different code.
    let _serial = serial();
    let dir = TempDir::new();
    let folder = dir.path().join("a-folder.txt");
    std::fs::create_dir(&folder).expect("a folder named like a txt file");
    let exe_like = dir.path().join("inert.voicen-t187");
    std::fs::write(&exe_like, b"inert, not a program").expect("write the inert file");
    let batch = dir.path().join("inert.bat");
    std::fs::write(&batch, b"rem inert").expect("write the inert batch file");

    for path in [folder.clone(), exe_like.clone(), batch.clone()] {
        let shown = path.clone();
        let result = bounded("a refused file", move || ShellTargetOpener.open_file(&path));
        let err = result.expect_err(&format!("ShellTargetOpener opened {shown:?}"));
        assert_eq!(
            err.raw_os_error(),
            Some(INVALID_PARAMETER),
            "{shown:?}: {err:?}"
        );
    }
    assert_eq!(
        std::fs::read(&exe_like).ok().as_deref(),
        Some(&b"inert, not a program"[..])
    );
    assert_eq!(
        std::fs::read(&batch).ok().as_deref(),
        Some(&b"rem inert"[..])
    );
}

#[test]
fn the_shell_target_opener_refuses_every_url_that_is_not_https_before_the_shell() {
    // I3: only an `https://` URL reaches ShellExecuteExW: http, file:, a custom protocol, a
    // bare path, a program, an empty string and an https-lookalike are `Err` with
    // ERROR_INVALID_PARAMETER (87) before any shell call (a `file:` URL or a program would run
    // here). Bite: no scheme check, `starts_with("http")`, a case-sensitive-only check that
    // lets `HTTPS`-spelt control characters through, the code of the shell instead of 87.
    let _serial = serial();
    for url in [
        "http://example.com/",
        "file:///C:/Windows/System32/calc.exe",
        "ms-settings:",
        "C:\\Windows\\System32\\calc.exe",
        "calc.exe",
        "",
        "httpsx://example.com/",
        " https://example.com/",
        "https:/example.com",
    ] {
        let owned = url.to_string();
        let result = bounded("a refused URL", move || ShellTargetOpener.open_url(&owned));
        let err = result.expect_err(&format!("ShellTargetOpener opened {url:?}"));
        assert_eq!(
            err.raw_os_error(),
            Some(INVALID_PARAMETER),
            "{url:?}: {err:?}"
        );
    }
}
