//! T-313 (spec 008 G11, T023): the call-subtitles wire fixture
//! `e2e/fixtures/call-subtitles-wire.json` is pinned by core (the `call_indicator_wire.rs`
//! pattern; docs/decisions/calls-ui.md D7: the fixture is core-generated and is never edited
//! by hand). Every case is the `SubtitleView` that `ViewState` (the one owner of the view
//! and the only caller of `SubtitleDisplay`) hands to a recording fake display, serialized
//! with serde_json; the fixture is compared with core both ways: each fixture key equals a
//! view core produces, and the fixture holds exactly the keys core produces (`_format`
//! included).
//!
//! The wire pinned here (specs/008-call-live-subtitles/contracts/ipc.md `SubtitleView`,
//! `Entry`; core-subtitles "Display port"):
//!
//! ```text
//! voicen_core::call::subtitles::board::{SubtitleView, SubtitleEntry, SubtitleStyle, ViewState,
//!                                      SubtitleDisplay, PhraseEvent, PhraseKey, PhraseFailure}
//! SubtitleView { rev: u64, lang: "en" | "ru", entries: Vec<SubtitleEntry>, recording: bool,
//!                warnings: Vec<IndicatorWarning { id, kind, text }>, style: SubtitleStyle }
//! SubtitleEntry: tagged `kind` = line { id, track, text } | failed { id, track, count, reason }
//!                | waiting { id, track }; `track` = mic | system; `reason` = the catalog text
//!                in `lang` (i18n SUBTITLES_REASON_*)
//! SubtitleStyle { fontPx, opacity, clickThrough }   // serde camelCase
//! ```

use std::sync::{Arc, Mutex};

use serde_json::Value;
use voicen_core::call::capture::CaptureStamp;
use voicen_core::call::indicator::{IndicatorTick, IndicatorWarning};
use voicen_core::call::subtitles::board::{
    PhraseEvent, PhraseFailure, PhraseKey, SubtitleDisplay, SubtitleStyle, SubtitleView, ViewState,
};
use voicen_core::call::{CallWarning, FailReason, Track};
use voicen_core::i18n::UiLanguage;

const FIXTURE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../e2e/fixtures/call-subtitles-wire.json"
));

/// How every key of the fixture is built: the fixture's `_format`.
const FORMAT: &str = "Core-checked wire data of the call-subtitles IPC (specs/008-call-live-subtitles contracts/ipc.md: the subtitles://view event payload and the call_subtitles_state reply, `SubtitleView`) for the Playwright IPC mock, the same pattern as call-indicator-wire.json. Each key is serde_json of the voicen_core::call::subtitles::board::SubtitleView that ViewState handed to a recording display. Every view state starts on a fresh board (entry ids from 1), opened with limit 4 and the default style (fontPx 18, opacity 80, clickThrough false); rev is 1 at open and grows by one per change. lines_en = four line entries alternating mic and system, rev 5; lines_ru = the same in ru with recording true, rev 6; kinds_en / kinds_ru = line mic, line system, failed mic (reason network), failed system (reason skipped), waiting mic, waiting system, the reasons rendered by Rust i18n in lang, rev 7; seq_oldest / seq_older / seq_newest = rev 2 / 3 / 4 of one en sequence, one line more each (the e2e tests emit the newest, then an older one, and answer call_subtitles_state with the oldest: an older rev is ignored); html_like = two lines whose text looks like HTML (an img with an onerror handler; tags), rev 3; overflow = four long lines that overflow 280 × 96 together, the second one unbroken word, the newest long enough to wrap onto two rows, rev 5; overflow_waiting = overflow plus two waiting marks (mic, system) after the newest line, rev 7; overflow_newest_too_long = two short lines and a newest phrase far too long to fit by itself (decisions #542), rev 4; click_through = style.clickThrough true, two lines, rev 4; warnings_ru = two warnings (id 1 trackLost, id 2 lowDisk) and two lines in ru, rev 4; ids_unsorted = three lines whose ids run 3, 2, 1 in the wire's order, the earliest phrase having been answered last, rev 4. Kept in sync by the core test e2e_call_subtitles_wire_fixture_matches_core (crates/voicen-core/tests/call_subtitles_wire.rs): when it fails, copy the value it prints. Never edit by hand to make an e2e test pass.";

/// The product default of `calls.subtitle_window`: the style the page is tested at.
const DEFAULT_STYLE: SubtitleStyle = SubtitleStyle {
    font_px: 18,
    opacity: 80,
    click_through: false,
};

/// Kept entries per view state: the most the user can set (`lines`, 2-4).
const LIMIT: usize = 4;

const GENERATION: u64 = 1;

// ---- a recording display ------------------------------------------------------------------

/// Every view `ViewState` hands the display, in call order.
#[derive(Default)]
struct Recorder {
    views: Mutex<Vec<SubtitleView>>,
}

impl SubtitleDisplay for Recorder {
    fn open(&self, view: SubtitleView) {
        self.push(view);
    }
    fn update(&self, view: SubtitleView) {
        self.push(view);
    }
    fn levels(&self, _tick: IndicatorTick) {}
    fn close(&self) {}
}

impl Recorder {
    fn push(&self, view: SubtitleView) {
        self.views.lock().unwrap().push(view);
    }

    /// The view with `rev`, as it went to the display.
    fn view(&self, rev: u64) -> SubtitleView {
        self.views
            .lock()
            .unwrap()
            .iter()
            .find(|v| v.rev == rev)
            .cloned()
            .unwrap_or_else(|| panic!("the display got no view with rev {rev}"))
    }

    /// The newest view the display got.
    fn last(&self) -> SubtitleView {
        self.views
            .lock()
            .unwrap()
            .last()
            .cloned()
            .expect("the display got a view")
    }
}

// ---- helpers --------------------------------------------------------------------------------

fn key(track: Track, seq: u64, start_ms: u64) -> PhraseKey {
    PhraseKey {
        track,
        seq,
        start: CaptureStamp::from_ms(start_ms),
    }
}

fn mic(seq: u64, start_ms: u64) -> PhraseKey {
    key(Track::Mic, seq, start_ms)
}

fn sys(seq: u64, start_ms: u64) -> PhraseKey {
    key(Track::System, seq, start_ms)
}

/// A fresh view state on a fresh board (entry ids from 1), opened: rev 1 is the empty view.
fn opened(lang: UiLanguage) -> (Arc<Recorder>, ViewState) {
    let rec = Arc::new(Recorder::default());
    let vs = ViewState::new(rec.clone(), lang, LIMIT, DEFAULT_STYLE);
    vs.open(GENERATION);
    (rec, vs)
}

fn line(vs: &ViewState, k: PhraseKey, text: &str) {
    vs.phrase(GENERATION, PhraseEvent::Recognised(k, text.into()));
}

fn failed(vs: &ViewState, k: PhraseKey, failure: PhraseFailure) {
    vs.phrase(GENERATION, PhraseEvent::Failed(k, failure));
}

fn waiting(vs: &ViewState, k: PhraseKey) {
    vs.phrase(GENERATION, PhraseEvent::Waiting(k));
}

fn wire<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).expect("serializes")
}

// ---- the cases: the wire of the view each one ends with --------------------------------------

/// `lines_en` / `lines_ru`: four lines alternating mic and system.
fn lines(lang: UiLanguage, recording: bool, texts: [&str; 4]) -> Value {
    let (rec, vs) = opened(lang);
    if recording {
        vs.set_recording(true);
    }
    line(&vs, mic(1, 1000), texts[0]);
    line(&vs, sys(2, 2000), texts[1]);
    line(&vs, mic(3, 3000), texts[2]);
    line(&vs, sys(4, 4000), texts[3]);
    wire(&rec.last())
}

/// `kinds_en` / `kinds_ru`: line, failed and waiting, each on both tracks.
fn kinds(lang: UiLanguage, texts: [&str; 2]) -> Value {
    let (rec, vs) = opened(lang);
    line(&vs, mic(1, 1000), texts[0]);
    line(&vs, sys(2, 2000), texts[1]);
    failed(
        &vs,
        mic(3, 3000),
        PhraseFailure::Engine(FailReason::Network),
    );
    failed(&vs, sys(4, 4000), PhraseFailure::Skipped);
    waiting(&vs, mic(5, 5000));
    waiting(&vs, sys(6, 6000));
    wire(&rec.last())
}

/// `seq_oldest`, `seq_older`, `seq_newest`: rev 2, 3 and 4 of one sequence, a line more each.
fn sequence() -> [Value; 3] {
    let (rec, vs) = opened(UiLanguage::En);
    line(&vs, mic(1, 1000), "First line of the sequence");
    line(&vs, sys(2, 2000), "Second line, from the other party");
    line(&vs, mic(3, 3000), "Third line, the newest one");
    [wire(&rec.view(2)), wire(&rec.view(3)), wire(&rec.view(4))]
}

/// `html_like`: text that must reach the page as text nodes only.
fn html_like() -> Value {
    let (rec, vs) = opened(UiLanguage::En);
    line(
        &vs,
        mic(1, 1000),
        r#"<img src=x onerror="window.__subtitlesXss=1">"#,
    );
    line(
        &vs,
        sys(2, 2000),
        "<b>bold</b> & <em>italic</em> & <script>window.__subtitlesXss=2</script>",
    );
    wire(&rec.last())
}

/// Four lines that overflow 280 × 96 together at the default style: the second is one
/// unbroken word, the newest wraps onto two rows.
fn long_lines(vs: &ViewState) {
    line(
        vs,
        mic(1, 1000),
        "Let us go through the agenda quickly before the others join the call",
    );
    line(
        vs,
        sys(2, 2000),
        "pneumonoultramicroscopicsilicovolcanoconiosispneumonoultramicroscopicsilicovolcanoconiosis",
    );
    line(
        vs,
        mic(3, 3000),
        "I will share the notes after the meeting, together with the recording",
    );
    line(
        vs,
        sys(4, 4000),
        "This newest phrase is long enough to wrap onto two rows",
    );
}

/// `overflow`: `long_lines`, nothing else.
fn overflow() -> Value {
    let (rec, vs) = opened(UiLanguage::En);
    long_lines(&vs);
    wire(&rec.last())
}

/// `overflow_waiting`: `overflow` and two waiting marks after the newest line.
fn overflow_waiting() -> Value {
    let (rec, vs) = opened(UiLanguage::En);
    long_lines(&vs);
    waiting(&vs, mic(5, 5000));
    waiting(&vs, sys(6, 6000));
    wire(&rec.last())
}

/// `overflow_newest_too_long`: the newest phrase cannot fit by itself (decisions #542).
fn overflow_newest_too_long() -> Value {
    let (rec, vs) = opened(UiLanguage::En);
    line(&vs, mic(1, 1000), "An older line");
    line(&vs, sys(2, 2000), "Another older line");
    line(
        &vs,
        mic(3, 3000),
        "This newest phrase is far too long to fit into the window by itself, so its first \
         rows are hidden and only its end stays visible: that is the rule for a phrase that \
         cannot fit, the oldest text goes first and the newest keeps its ending on screen.",
    );
    wire(&rec.last())
}

/// `click_through`: the style with click-through on.
fn click_through() -> Value {
    let (rec, vs) = opened(UiLanguage::En);
    vs.set_style(SubtitleStyle {
        click_through: true,
        ..DEFAULT_STYLE
    });
    line(&vs, mic(1, 1000), "Click through is on");
    line(&vs, sys(2, 2000), "The tray turns subtitles off");
    wire(&rec.last())
}

/// `warnings_ru`: two warnings and two lines, in ru.
fn warnings_ru() -> Value {
    let (rec, vs) = opened(UiLanguage::Ru);
    vs.set_warnings(vec![
        IndicatorWarning::of(
            1,
            &CallWarning::TrackLost {
                track: Track::System,
            },
            UiLanguage::Ru,
        ),
        IndicatorWarning::of(2, &CallWarning::LowDisk, UiLanguage::Ru),
    ]);
    line(&vs, mic(1, 1000), "Строка при предупреждениях");
    line(&vs, sys(2, 2000), "Вторая строка, собеседник");
    wire(&rec.last())
}

/// `ids_unsorted`: the ids run 3, 2, 1 in the wire's order (the earliest phrase was
/// answered last).
fn ids_unsorted() -> Value {
    let (rec, vs) = opened(UiLanguage::En);
    line(&vs, sys(1, 3000), "Third in order");
    line(&vs, mic(2, 2000), "Second in order");
    line(&vs, mic(3, 1000), "First in order");
    wire(&rec.last())
}

/// Every case under its fixture key.
fn cases() -> Vec<(&'static str, Value)> {
    let [seq_oldest, seq_older, seq_newest] = sequence();
    vec![
        (
            "lines_en",
            lines(
                UiLanguage::En,
                false,
                [
                    "Hello, can you hear me?",
                    "Yes, loud and clear.",
                    "Good, let us start with the agenda.",
                    "Sure, go ahead.",
                ],
            ),
        ),
        (
            "lines_ru",
            lines(
                UiLanguage::Ru,
                true,
                [
                    "Алло, меня хорошо слышно?",
                    "Да, вас слышно отлично.",
                    "Отлично, начнём с повестки.",
                    "Конечно, пожалуйста, начинайте.",
                ],
            ),
        ),
        (
            "kinds_en",
            kinds(UiLanguage::En, ["Hello there", "Hi, good to hear you"]),
        ),
        (
            "kinds_ru",
            kinds(
                UiLanguage::Ru,
                ["Здравствуйте, меня слышно?", "Да, привет, всё слышно"],
            ),
        ),
        ("seq_oldest", seq_oldest),
        ("seq_older", seq_older),
        ("seq_newest", seq_newest),
        ("html_like", html_like()),
        ("overflow", overflow()),
        ("overflow_waiting", overflow_waiting()),
        ("overflow_newest_too_long", overflow_newest_too_long()),
        ("click_through", click_through()),
        ("warnings_ru", warnings_ru()),
        ("ids_unsorted", ids_unsorted()),
    ]
}

#[test]
fn e2e_call_subtitles_wire_fixture_matches_core() {
    // Acceptance (Investigation, red tests, row "wire"): the fixture equals the views
    // `ViewState` produces through a recording fake display. Bite: a renamed field
    // (`fontPx`, `clickThrough`), a renamed kind (`failed`), a renamed track, a changed
    // entry order (sorted by id), a changed catalog text in en or ru, each without
    // regenerating the fixture; and a key the fixture holds that core no longer produces
    // (the key sets are compared both ways). When more than one key differs, the whole
    // fixture as core produces it is printed once: copy it.
    let fixture: Value = serde_json::from_str(FIXTURE)
        .unwrap_or_else(|e| panic!("call-subtitles-wire.json is valid JSON: {e}"));
    let cases = cases();
    let object = fixture.as_object().expect("the fixture is an object");
    let differing: Vec<&str> = cases
        .iter()
        .filter(|(key, core)| object.get(*key) != Some(core))
        .map(|(key, _)| *key)
        .collect();
    if differing.len() > 1 {
        let mut whole = serde_json::Map::new();
        whole.insert("_format".into(), Value::String(FORMAT.into()));
        for (key, core) in &cases {
            whole.insert((*key).into(), core.clone());
        }
        eprintln!(
            "call-subtitles-wire.json differs in {} keys {differing:?}; as core produces it:\n{}",
            differing.len(),
            serde_json::to_string_pretty(&Value::Object(whole)).unwrap_or_default(),
        );
    }
    for (key, core) in &cases {
        let got = object
            .get(*key)
            .unwrap_or_else(|| panic!("the fixture has no `{key}`; core produces {core}"));
        assert_eq!(
            got, core,
            "fixture `{key}` differs from core; copy this value: {core}"
        );
    }
    let mut want: Vec<&str> = cases.iter().map(|(key, _)| *key).collect();
    want.push("_format");
    want.sort_unstable();
    let mut have: Vec<&str> = object.keys().map(String::as_str).collect();
    have.sort_unstable();
    assert_eq!(have, want, "the fixture holds exactly the core cases");
}

#[test]
fn the_cases_keep_what_the_e2e_tests_take_from_them() {
    // The page's e2e tests (e2e/call-subtitles.spec.ts, T-313) take their inputs from the
    // fixture. These are the premises they rely on, pinned so that a regenerated fixture
    // cannot lose one silently: without the long word, "no horizontal overflow" would
    // pass for nothing. Bite: a sequence changed in this file.
    let cases = cases();
    let case = |name: &str| {
        cases
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value)
            .unwrap_or_else(|| panic!("no case {name}"))
    };
    let entries = |name: &str| -> &[Value] { case(name)["entries"].as_array().expect("entries") };
    let texts = |name: &str| -> Vec<&str> {
        entries(name)
            .iter()
            .filter(|e| e["kind"] == "line")
            .map(|e| e["text"].as_str().expect("a line has text"))
            .collect()
    };
    let rev = |name: &str| case(name)["rev"].as_u64().expect("rev");

    // seq_*: revs strictly up, a line more each time, the newest holding a line the oldest lacks
    assert!(rev("seq_oldest") < rev("seq_older") && rev("seq_older") < rev("seq_newest"));
    assert!(texts("seq_oldest").len() < texts("seq_older").len());
    assert!(texts("seq_older").len() < texts("seq_newest").len());
    assert!(texts("seq_newest")
        .iter()
        .any(|t| !texts("seq_oldest").contains(t)));

    // ids_unsorted: not ascending in the wire's order; every other case ascending
    let ids = |name: &str| -> Vec<u64> {
        entries(name)
            .iter()
            .map(|e| e["id"].as_u64().expect("id"))
            .collect()
    };
    assert_eq!(ids("ids_unsorted"), vec![3, 2, 1]);
    for (name, _) in &cases {
        if *name != "ids_unsorted" {
            let ids = ids(name);
            assert!(ids.windows(2).all(|w| w[0] < w[1]), "{name}: {ids:?}");
        }
    }

    // html_like: an image tag with an onerror handler and more tags
    let html = texts("html_like").concat();
    assert!(html.contains("<img") && html.contains("onerror=") && html.contains("<script>"));

    // overflow: four lines, one unbroken word of 60+ characters, a newest line of 50+
    let overflow = texts("overflow");
    let longest_word = overflow
        .iter()
        .flat_map(|t| t.split(' '))
        .map(str::len)
        .max()
        .expect("a word");
    assert_eq!(overflow.len(), 4);
    assert!(longest_word >= 60, "{longest_word}");
    assert!(overflow[3].len() >= 50, "{}", overflow[3].len());

    // overflow_waiting: the same lines, then two waiting marks of different tracks
    let waiting = entries("overflow_waiting");
    assert_eq!(texts("overflow_waiting"), overflow);
    assert_eq!(waiting.len(), 6);
    assert!(waiting[4]["kind"] == "waiting" && waiting[5]["kind"] == "waiting");
    assert_ne!(waiting[4]["track"], waiting[5]["track"]);

    // overflow_newest_too_long: the newest line alone cannot fit 280 × 96
    assert!(texts("overflow_newest_too_long")[2].len() >= 200);

    // the rest of the wire: all three kinds on both tracks, click-through, warnings
    for name in ["kinds_en", "kinds_ru"] {
        let kinds: Vec<&str> = entries(name)
            .iter()
            .map(|e| e["kind"].as_str().expect("kind"))
            .collect();
        assert_eq!(
            kinds,
            vec!["line", "line", "failed", "failed", "waiting", "waiting"]
        );
        let tracks: Vec<&str> = entries(name)
            .iter()
            .map(|e| e["track"].as_str().expect("track"))
            .collect();
        assert_eq!(
            tracks,
            vec!["mic", "system", "mic", "system", "mic", "system"]
        );
    }
    assert_eq!(case("click_through")["style"]["clickThrough"], true);
    assert_eq!(case("lines_ru")["recording"], true);
    let warnings = case("warnings_ru")["warnings"]
        .as_array()
        .expect("warnings");
    assert_eq!(warnings.len(), 2);
    assert!(warnings.iter().all(|w| {
        w["id"].is_u64()
            && w["kind"].is_string()
            && w["text"].as_str().is_some_and(|t| !t.is_empty())
    }));
}
