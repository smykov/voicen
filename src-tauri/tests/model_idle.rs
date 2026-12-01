//! T-245 (T-017 review follow-ups r1#1, r1#2; decisions #384): the built-in model's idle
//! unload (NFR-03) and its unload on a settings change (FR-012) over the shell's one
//! assembly path (`build_app` -> `assemble` -> `wire`, the body `run()` shares), through
//! Tauri's mock runtime. Windows CI only (decision #5): none of this runs on the Linux dev
//! host; the red evidence is the `ci.yml` run on `wip/T-245`.
//!
//! Pinned behaviour: `wire` starts the `voicen-model-idle` thread over the residency
//! attached to the `LocalModels` it was given (`LocalModels::with_residency`) and over the
//! settings service it manages. Each test hands `build_app` a `LocalModels` carrying a
//! residency it also keeps (`ModelResidency::new(fake loader, stepped clock, idle)`), so the
//! residency `wire` uses is the one the test observes through `loaded()`.
//!
//! - `a_settings_save_off_the_builtin_engine_unloads_the_resident_model`: a model is
//!   resident, the idle period is far from over; a save with another engine must unload it
//!   (only `on_settings` can: `tick` is not due). Red today: `wire` starts no thread.
//! - `an_idle_period_past_the_timeout_unloads_the_resident_model`: a model is resident, no
//!   save happens, the stepped clock passes the idle period; only the thread's `tick` (every
//!   `MODEL_IDLE_TICK`, 5 s) can unload it. Red today: `wire` starts no thread.
//!
//! The spawn-failure line (`model_idle_failed`) cannot be forced by a test (a thread spawn
//! error, as T-220's `call_start_failed`): the core vocabulary test
//! (`crates/voicen-core/tests/diag_format.rs`) and review cover it.
//!
//! Waits are on state through `timing_support` (no sleep, no ceiling); the model is a fake,
//! no whisper.cpp, no network, no key. The "model" file is four ggml-magic bytes in a
//! `TempDir`; the runner's `%LOCALAPPDATA%\Voicen` is never written.

#![cfg(windows)]

mod timing_support;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tauri::test::{mock_builder, mock_context, noop_assets, MockRuntime};
use tauri::App;
use voicen_core::autostart::{Autostart, FakeAutostart};
use voicen_core::clock::MonotonicClock;
use voicen_core::diag::Log;
use voicen_core::engine::speech_model::{Abort, SpeechModel, SpeechModelLoader};
use voicen_core::failure::FailureReason;
use voicen_core::local_models::catalog::{ModelId, MODELS};
use voicen_core::local_models::residency::ModelResidency;
use voicen_core::local_models::service::LocalModels;
use voicen_core::secrets::{CredentialStore, FakeCredentialStore, KeyEdits};
use voicen_core::settings::service::{SaveOutcome, SaveRequest, SettingsService};
use voicen_core::settings::EngineKind;
use voicen_core::test_support::local_models::FakeDisk;
use voicen_core::test_support::TempDir;
use voicen_core::timeouts::Timeouts;
use voicen_lib::settings_ipc::load_settings;

/// The residency's idle period in these tests: far above anything a save-driven test waits,
/// so only `on_settings` can unload there; the clock test steps past it.
const IDLE: Duration = Duration::from_secs(600);
/// The ggml magic as `residency::check_file` reads it (the first four bytes of a model file).
const GGML_MAGIC: [u8; 4] = *b"lmgg";
/// A loopback port nothing listens on (fake data); the save never connects to it.
const LOCAL_SERVER_URL: &str = "http://127.0.0.1:9/v1";

// ---- fakes (written here: core's tests/local_support cannot be `#[path]`-included) -------

struct FakeModel;

impl SpeechModel for FakeModel {
    fn transcribe(
        &mut self,
        _pcm: &[f32],
        _language: Option<&str>,
        _abort: &Abort,
    ) -> Result<String, FailureReason> {
        Ok(String::new())
    }
}

/// Loads a trivial model; the residency has already checked the file's magic.
struct FakeLoader;

impl SpeechModelLoader for FakeLoader {
    fn load(&self, _path: &Path) -> Result<Box<dyn SpeechModel>, FailureReason> {
        Ok(Box::new(FakeModel))
    }
}

/// A monotonic clock that moves only when the test steps it.
struct SteppedClock {
    base: Instant,
    offset: Mutex<Duration>,
}

impl SteppedClock {
    fn new() -> Arc<SteppedClock> {
        Arc::new(SteppedClock {
            base: timing_support::now(),
            offset: Mutex::new(Duration::ZERO),
        })
    }

    fn advance(&self, by: Duration) {
        *self.offset.lock().unwrap_or_else(PoisonError::into_inner) += by;
    }
}

impl MonotonicClock for SteppedClock {
    fn now(&self) -> Instant {
        self.base + *self.offset.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

// ---- harness ------------------------------------------------------------------------------

/// The log handed to `load_settings` / `build_app`: its folder lies under this test exe (a
/// file), so it stays degraded and writes nothing.
fn discard_log() -> Arc<Log> {
    let exe = std::env::current_exe().expect("current_exe");
    voicen_lib::diag::start(exe.join("logs"), Box::new(|_| {}))
}

struct World {
    _tmp: TempDir,
    model_file: PathBuf,
    clock: Arc<SteppedClock>,
    residency: Arc<ModelResidency>,
    service: Arc<SettingsService>,
    _app: App<MockRuntime>,
}

/// The app as `run()` assembles it (`build_app`), over a `LocalModels` that carries a
/// residency built from the fakes; nothing is loaded yet.
fn world() -> World {
    let tmp = TempDir::new();
    let data = tmp.path().to_path_buf();
    let model_file = data.join("tiny.bin");
    std::fs::write(&model_file, GGML_MAGIC).expect("write the fake model file");
    let clock = SteppedClock::new();
    let residency = Arc::new(ModelResidency::new(
        Arc::new(FakeLoader) as Arc<dyn SpeechModelLoader>,
        Arc::clone(&clock) as Arc<dyn MonotonicClock>,
        IDLE,
    ));
    let (models, cleanup) = LocalModels::open(
        data.join("models"),
        FakeDisk::with_available(1 << 30),
        Timeouts::default(),
        MODELS,
    );
    cleanup.expect("cleanup_at_start");
    let models = Arc::new(models.with_residency(Arc::clone(&residency)));
    let keys: Arc<dyn CredentialStore> = Arc::new(FakeCredentialStore::new());
    let autostart: Arc<dyn Autostart> = Arc::new(FakeAutostart::new());
    let (service, _) = load_settings(
        data,
        keys,
        autostart,
        models.store(),
        None,
        &discard_log(),
    );
    let app = voicen_lib::build_app(
        mock_builder(),
        mock_context(noop_assets()),
        Arc::clone(&service),
        models,
        discard_log(),
    )
    .expect("mock app builds");
    World {
        _tmp: tmp,
        model_file,
        clock,
        residency,
        service,
        _app: app,
    }
}

impl World {
    /// Loads `tiny` through the residency's prewarm and waits until it is resident.
    #[track_caller]
    fn load_a_model(&self) {
        self.residency
            .prewarm(ModelId::Tiny, self.model_file.clone());
        assert!(
            timing_support::eventually(|| self.residency.loaded() == Some(ModelId::Tiny)),
            "premise: the prewarm never made the model resident"
        );
    }

    /// Saves the one valid draft that is not the built-in engine.
    #[track_caller]
    fn save_other_engine(&self) {
        let mut settings = (*self.service.snapshot()).clone();
        settings.engine = EngineKind::LocalServer;
        settings.local_server.base_url = LOCAL_SERVER_URL.to_string();
        match self.service.save(SaveRequest {
            settings,
            keys: KeyEdits::default(),
        }) {
            SaveOutcome::Saved { .. } => {}
            other => panic!("premise: the save is refused: {other:?}"),
        }
    }
}

// ---- tests --------------------------------------------------------------------------------

/// Acceptance 2 (settings clause) and 3: a save that drops the built-in engine unloads the
/// resident model, through the thread `wire` starts. The idle period (600 s on a clock that
/// never moves here) is not due, so only `on_settings` can unload.
#[test]
fn a_settings_save_off_the_builtin_engine_unloads_the_resident_model() {
    let w = world();
    w.load_a_model();
    w.save_other_engine();
    assert!(
        timing_support::eventually(|| w.residency.loaded().is_none()),
        "the resident model is still loaded after a save with another engine: no idle thread \
         follows the settings (on_settings never ran)"
    );
}

/// Acceptance 2 (idle clause) and 3: with no save, an idle period past the timeout unloads
/// the resident model. The wait is on state and ends only at the thread's `tick` (every
/// `MODEL_IDLE_TICK`, 5 s), which finds the stepped clock past the deadline.
#[test]
fn an_idle_period_past_the_timeout_unloads_the_resident_model() {
    let w = world();
    w.load_a_model();
    w.clock.advance(IDLE + Duration::from_secs(1));
    assert!(
        timing_support::eventually(|| w.residency.loaded().is_none()),
        "the resident model is still loaded past the idle timeout: no idle thread ticks \
         (tick never ran)"
    );
}
