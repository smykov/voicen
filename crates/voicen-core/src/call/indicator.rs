//! The call indicator model and its IPC wire (spec 007 contracts/ipc.md `IndicatorState`,
//! `IndicatorTick`, `IndicatorWarning`; T-126). Pure values: every text is rendered here in
//! Rust from the i18n catalog, so the UI shows what core decided. [`place_indicator`] is
//! the window's pure placement over the monitors' work areas (T-130), and
//! [`place_subtitles`] the subtitles window's, position and size (T-309); both choose the
//! area by one shared rule.
//!
//! `e2e/fixtures/call-indicator-wire.json` is pinned against these values by
//! `tests/call_indicator_wire.rs`.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use serde::Serialize;

use crate::call::events::{CallWarning, Track};
use crate::i18n::{
    text, MessageId, UiLanguage, INDICATOR_HEADPHONES, INDICATOR_REMINDER,
    WARNING_CANT_HEAR_OTHER_PARTY, WARNING_CANT_HEAR_YOU, WARNING_COMMUNICATIONS_DEVICE,
    WARNING_LOW_DISK, WARNING_MIC_CHANGED, WARNING_PROVIDER_NOTICE, WARNING_TRACK_LOST_MIC,
    WARNING_TRACK_LOST_SYSTEM,
};
use crate::settings::{IndicatorPosition, SubtitlePlacement};

/// What the call indicator window shows (`indicator://state`, `call_indicator_state`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndicatorState {
    /// The language of every text in this state, and of the page's own labels: the call's
    /// language while it records; for idle, the settings language when it was built.
    pub lang: UiLanguage,
    pub recording: bool,
    pub reminder_visible: bool,
    /// The recording reminder; empty when `reminder_visible` is false.
    pub reminder_text: String,
    /// The headphones hint; empty when `reminder_visible` is false.
    pub headphones_hint: String,
    pub warnings: Vec<IndicatorWarning>,
}

impl IndicatorState {
    /// No call: nothing shown; `lang` is the language the page's own labels use.
    pub fn idle(lang: UiLanguage) -> IndicatorState {
        IndicatorState {
            lang,
            recording: false,
            reminder_visible: false,
            reminder_text: String::new(),
            headphones_hint: String::new(),
            warnings: Vec::new(),
        }
    }

    /// A recording call; the reminder and the headphones hint are rendered in `lang` when
    /// `reminder_visible`, and both are empty otherwise.
    pub fn recording(
        lang: UiLanguage,
        reminder_visible: bool,
        warnings: Vec<IndicatorWarning>,
    ) -> IndicatorState {
        let shown = |id: MessageId| {
            if reminder_visible {
                text(lang, id, &[])
            } else {
                String::new()
            }
        };
        IndicatorState {
            lang,
            recording: true,
            reminder_visible,
            reminder_text: shown(INDICATOR_REMINDER),
            headphones_hint: shown(INDICATOR_HEADPHONES),
            warnings,
        }
    }
}

/// The live levels of a recording call (`indicator://tick`, at most 10 per second).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndicatorTick {
    /// Time since the start of the call.
    pub elapsed_ms: u64,
    /// Linear RMS (0..1) of the latest 100 ms window of each track.
    pub mic_level: f32,
    pub system_level: f32,
    /// A track judged silent by the FR-013 rule (T-149): `true` from the `cant_hear` warning
    /// of that track until the track's next speech second.
    pub mic_silent: bool,
    pub system_silent: bool,
}

/// The wire kind of an indicator warning (both lost tracks share `trackLost`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum WarningKind {
    CommunicationsDevice,
    TrackLost,
    MicChanged,
    CantHearOtherParty,
    CantHearYou,
    LowDisk,
    ProviderNotice,
}

/// One warning line of the indicator: the caller's id, its kind and its rendered text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IndicatorWarning {
    pub id: u32,
    pub kind: WarningKind,
    pub text: String,
}

impl IndicatorWarning {
    /// `warning` rendered in `lang`; the provider notice carries its host in the text.
    pub fn of(id: u32, warning: &CallWarning, lang: UiLanguage) -> IndicatorWarning {
        let (kind, text) = match warning {
            CallWarning::CommunicationsDeviceDiffers => (
                WarningKind::CommunicationsDevice,
                text(lang, WARNING_COMMUNICATIONS_DEVICE, &[]),
            ),
            CallWarning::TrackLost { track } => (
                WarningKind::TrackLost,
                text(
                    lang,
                    match track {
                        Track::Mic => WARNING_TRACK_LOST_MIC,
                        Track::System => WARNING_TRACK_LOST_SYSTEM,
                    },
                    &[],
                ),
            ),
            CallWarning::MicChanged => (
                WarningKind::MicChanged,
                text(lang, WARNING_MIC_CHANGED, &[]),
            ),
            CallWarning::CantHearOtherParty => (
                WarningKind::CantHearOtherParty,
                text(lang, WARNING_CANT_HEAR_OTHER_PARTY, &[]),
            ),
            CallWarning::CantHearYou => (
                WarningKind::CantHearYou,
                text(lang, WARNING_CANT_HEAR_YOU, &[]),
            ),
            CallWarning::LowDisk => (WarningKind::LowDisk, text(lang, WARNING_LOW_DISK, &[])),
            CallWarning::ProviderNotice { host } => (
                WarningKind::ProviderNotice,
                text(lang, WARNING_PROVIDER_NOTICE, &[("host", host.as_str())]),
            ),
        };
        IndicatorWarning { id, kind, text }
    }
}

/// The warnings of one call (data-model "CallWarning and CallNotice", D4 of
/// docs/decisions/call-session.md): each entry has an id unique within the call, starting
/// at 1. A warning equal to one still listed (same kind, same track for `TrackLost`) is not
/// added again; a dismissed one is added again, with a new id, at its next raise.
#[derive(Debug, Clone)]
pub struct WarningList {
    items: Vec<(u32, CallWarning)>,
    next_id: u32,
}

impl Default for WarningList {
    fn default() -> WarningList {
        WarningList::new()
    }
}

impl WarningList {
    pub fn new() -> WarningList {
        WarningList {
            items: Vec::new(),
            next_id: 1,
        }
    }

    /// Adds `warning` at the end; its id, or `None` when an equal warning is listed.
    pub fn raise(&mut self, warning: CallWarning) -> Option<u32> {
        if self.items.iter().any(|(_, w)| *w == warning) {
            return None;
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.items.push((id, warning));
        Some(id)
    }

    /// Removes the entry with `id`; `false` when no entry has it.
    pub fn dismiss(&mut self, id: u32) -> bool {
        let before = self.items.len();
        self.items.retain(|(i, _)| *i != id);
        self.items.len() != before
    }

    /// The listed warnings in raise order, rendered in `lang`.
    pub fn items(&self, lang: UiLanguage) -> Vec<IndicatorWarning> {
        self.items
            .iter()
            .map(|(id, w)| IndicatorWarning::of(*id, w, lang))
            .collect()
    }
}

/// One monitor's work area in screen pixels (the monitor minus the taskbar); `right` and
/// `bottom` are exclusive. In a slice given to [`place_indicator`] or
/// [`place_subtitles`] the first entry is the primary monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkArea {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// The inset of the default placements from the primary work area's edge: the
/// indicator's from its top-right, the subtitles window's from its bottom.
pub const INDICATOR_DEFAULT_MARGIN: i32 = 16;

/// The window's top-left on screen for a window of `size` (width, height) pixels (T-130).
///
/// - `stored = None`: the top-right of the primary (first) work area, inset by
///   [`INDICATOR_DEFAULT_MARGIN`].
/// - `stored` fully inside some work area: returned unchanged.
/// - Otherwise the window is moved the least that puts it fully inside one work area:
///   the one it overlaps most (by pixels), or, when it overlaps none, the nearest one
///   (rect-to-rect gap; ties go to the earlier entry). A window larger than that area is
///   pinned to the area's left/top.
///
/// An empty `work_areas` keeps `stored` (or `(0, 0)` without one): nothing to clamp to.
pub fn place_indicator(
    stored: Option<IndicatorPosition>,
    size: (i32, i32),
    work_areas: &[WorkArea],
) -> IndicatorPosition {
    let Some(stored) = stored else {
        let Some(primary) = work_areas.first() else {
            return IndicatorPosition { x: 0, y: 0 };
        };
        let default = IndicatorPosition {
            x: primary
                .right
                .saturating_sub(size.0)
                .saturating_sub(INDICATOR_DEFAULT_MARGIN),
            y: primary.top.saturating_add(INDICATOR_DEFAULT_MARGIN),
        };
        return clamp_into(default, size, primary);
    };
    let rect = Rect::of(stored, size);
    if work_areas.iter().any(|a| rect.inside(a)) {
        return stored;
    }
    match choose_area(rect, work_areas) {
        Some(area) => clamp_into(stored, size, area),
        None => stored,
    }
}

/// The subtitles window's placement for a window of `default_size` (width, height)
/// pixels, in the virtual-screen pixels of the setting (T-309, spec 008 G07). The area
/// is chosen as [`place_indicator`] chooses it; what that fixed-size window never needed
/// is added: the size is limited to the chosen area first, so a saved size larger than
/// the monitor shrinks to fit and the window ends up fully visible (decision #541).
///
/// - `stored` fully inside some work area: returned unchanged, size included.
/// - Otherwise the area is the one [`place_indicator`] takes for a window of the stored
///   position and size, the size is limited to that area, and the window is moved the
///   least that puts it fully inside.
/// - `stored = None`: `default_size` limited to the primary (first) work area, x centred
///   in it, the bottom edge [`INDICATOR_DEFAULT_MARGIN`] above its bottom, then clamped.
///
/// Width and height are `u32` (the settings file can be edited by hand) and the
/// coordinates `i32`: the sizes are taken as `i32` with saturation and the positions are
/// computed in `i64`, so no value overflows or panics. An empty `work_areas` keeps
/// `stored` (or `(0, 0)` with `default_size`): nothing to clamp to.
pub fn place_subtitles(
    stored: Option<SubtitlePlacement>,
    default_size: (u32, u32),
    work_areas: &[WorkArea],
) -> SubtitlePlacement {
    let Some(stored) = stored else {
        let Some(primary) = work_areas.first() else {
            return SubtitlePlacement {
                x: 0,
                y: 0,
                width: default_size.0,
                height: default_size.1,
            };
        };
        let (w, h) = limit_size(
            (size_i32(default_size.0), size_i32(default_size.1)),
            primary,
        );
        let centred = i64::from(primary.left)
            + (i64::from(primary.right) - i64::from(primary.left) - i64::from(w)) / 2;
        let above_bottom =
            i64::from(primary.bottom) - i64::from(INDICATOR_DEFAULT_MARGIN) - i64::from(h);
        let placed = clamp_into(
            IndicatorPosition {
                x: axis_i32(centred),
                y: axis_i32(above_bottom),
            },
            (w, h),
            primary,
        );
        return SubtitlePlacement {
            x: placed.x,
            y: placed.y,
            width: size_u32(w),
            height: size_u32(h),
        };
    };
    let size = (size_i32(stored.width), size_i32(stored.height));
    let position = IndicatorPosition {
        x: stored.x,
        y: stored.y,
    };
    let rect = Rect::of(position, size);
    if work_areas.iter().any(|a| rect.inside(a)) {
        return stored;
    }
    let Some(area) = choose_area(rect, work_areas) else {
        return stored;
    };
    let (w, h) = limit_size(size, area);
    let placed = clamp_into(position, (w, h), area);
    SubtitlePlacement {
        x: placed.x,
        y: placed.y,
        width: size_u32(w),
        height: size_u32(h),
    }
}

/// The area a window at `rect` belongs to when it lies inside none: the one it overlaps
/// most (by pixels), or, when it overlaps none, the nearest one (rect-to-rect gap; ties
/// go to the earlier entry). The one rule both [`place_indicator`] and
/// [`place_subtitles`] follow. `None` for an empty list.
fn choose_area(rect: Rect, work_areas: &[WorkArea]) -> Option<&WorkArea> {
    let mut best: Option<(&WorkArea, i64)> = None;
    for area in work_areas {
        let overlap = rect.overlap(area);
        if overlap > 0 && best.is_none_or(|(_, o)| overlap > o) {
            best = Some((area, overlap));
        }
    }
    match best {
        Some((area, _)) => Some(area),
        None => {
            let mut nearest: Option<(&WorkArea, i64)> = None;
            for area in work_areas {
                let gap = rect.gap(area);
                if nearest.is_none_or(|(_, g)| gap < g) {
                    nearest = Some((area, gap));
                }
            }
            nearest.map(|(area, _)| area)
        }
    }
}

/// A `size` that fits `area`: each dimension limited to the area's own (never below 0),
/// so that [`clamp_into`] can put the whole window inside instead of pinning an
/// oversized one to the area's left/top.
fn limit_size(size: (i32, i32), area: &WorkArea) -> (i32, i32) {
    (
        size.0.min(area.right.saturating_sub(area.left).max(0)),
        size.1.min(area.bottom.saturating_sub(area.top).max(0)),
    )
}

/// A `u32` size as the `i32` the placement computes with: a value beyond `i32::MAX`
/// (a hand-edited file) saturates instead of wrapping to a negative "fitting" size.
fn size_i32(v: u32) -> i32 {
    i32::try_from(v).unwrap_or(i32::MAX)
}

/// A size [`limit_size`] gave back as the setting's `u32` (never negative).
fn size_u32(v: i32) -> u32 {
    u32::try_from(v.max(0)).unwrap_or(0)
}

/// An `i64` position axis as `i32`, saturating: a default computed beyond the `i32`
/// range (an area at its edge, a huge size) is clamped into the area right after.
fn axis_i32(v: i64) -> i32 {
    v.clamp(i64::from(i32::MIN), i64::from(i32::MAX))
        .try_into()
        .unwrap_or(i32::MAX)
}

/// `p` moved the least that puts a `size` window inside `area`; pinned to its left/top
/// when the window is larger than the area.
fn clamp_into(p: IndicatorPosition, size: (i32, i32), area: &WorkArea) -> IndicatorPosition {
    let axis = |v: i32, low: i32, high_exclusive: i32, len: i32| {
        v.min(high_exclusive.saturating_sub(len)).max(low)
    };
    IndicatorPosition {
        x: axis(p.x, area.left, area.right, size.0),
        y: axis(p.y, area.top, area.bottom, size.1),
    }
}

/// A window rectangle in i64, so sums and products of screen coordinates never overflow.
struct Rect {
    left: i64,
    top: i64,
    right: i64,
    bottom: i64,
}

impl Rect {
    fn of(p: IndicatorPosition, size: (i32, i32)) -> Rect {
        Rect {
            left: i64::from(p.x),
            top: i64::from(p.y),
            right: i64::from(p.x) + i64::from(size.0),
            bottom: i64::from(p.y) + i64::from(size.1),
        }
    }

    fn inside(&self, a: &WorkArea) -> bool {
        self.left >= i64::from(a.left)
            && self.top >= i64::from(a.top)
            && self.right <= i64::from(a.right)
            && self.bottom <= i64::from(a.bottom)
    }

    /// The shared area in pixels (0 when apart).
    fn overlap(&self, a: &WorkArea) -> i64 {
        let w = self.right.min(i64::from(a.right)) - self.left.max(i64::from(a.left));
        let h = self.bottom.min(i64::from(a.bottom)) - self.top.max(i64::from(a.top));
        w.max(0) * h.max(0)
    }

    /// The squared distance between the rectangles (0 when they touch or overlap).
    fn gap(&self, a: &WorkArea) -> i64 {
        let dx = (i64::from(a.left) - self.right)
            .max(self.left - i64::from(a.right))
            .max(0);
        let dy = (i64::from(a.top) - self.bottom)
            .max(self.top - i64::from(a.bottom))
            .max(0);
        dx.saturating_mul(dx).saturating_add(dy.saturating_mul(dy))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::SubtitlePlacement;

    // ---- T-309 (spec 008 G07): `place_subtitles` ----
    //
    // Expected placements are spelled from the task record (Investigation › Placement)
    // and decisions #541, not derived from the code under test. `place_indicator`'s own
    // results are pinned with spelled-out values by `tests/indicator_placement.rs`; the
    // one test here that compares against it pins the invariant that both window kinds
    // choose the area by one shared rule.

    fn wa(left: i32, top: i32, right: i32, bottom: i32) -> WorkArea {
        WorkArea {
            left,
            top,
            right,
            bottom,
        }
    }

    /// 1920x1040 (a taskbar below), the primary monitor.
    fn primary() -> WorkArea {
        wa(0, 0, 1920, 1040)
    }

    /// 1280x1024 to the left of the primary: its coordinates are negative.
    fn left_monitor() -> WorkArea {
        wa(-1280, 0, 0, 1024)
    }

    /// 1920x1080 to the right of the primary.
    fn right_monitor() -> WorkArea {
        wa(1920, 0, 3840, 1080)
    }

    fn at(x: i32, y: i32, width: u32, height: u32) -> SubtitlePlacement {
        SubtitlePlacement {
            x,
            y,
            width,
            height,
        }
    }

    /// `p`'s rectangle lies wholly inside `a` (in i64, so no test overflows either).
    fn inside(p: SubtitlePlacement, a: &WorkArea) -> bool {
        i64::from(p.x) >= i64::from(a.left)
            && i64::from(p.y) >= i64::from(a.top)
            && i64::from(p.x) + i64::from(p.width) <= i64::from(a.right)
            && i64::from(p.y) + i64::from(p.height) <= i64::from(a.bottom)
    }

    fn inside_one(p: SubtitlePlacement, areas: &[WorkArea]) -> bool {
        areas.iter().any(|a| inside(p, a))
    }

    #[test]
    fn a_placement_on_a_removed_monitor_comes_back_inside_the_nearest_area_with_its_size_kept() {
        // T-309 Acceptance 1, failure branch: the stored monitor is gone (left of
        // everything, with negative coordinates; right of everything; below; above).
        // The window comes back fully inside the nearest area by the rule of
        // `place_indicator`, with the size it had. Bite: the stored placement returned
        // as it is (an invisible window), the first area whatever the distance, the
        // default placement instead of the nearest one, the size changed.
        assert_eq!(
            place_subtitles(Some(at(-700, 500, 600, 200)), (600, 200), &[primary()]),
            at(0, 500, 600, 200),
            "the left monitor was unplugged: pulled to the only area's left edge"
        );
        assert_eq!(
            place_subtitles(
                Some(at(-2500, 300, 600, 200)),
                (600, 200),
                &[primary(), left_monitor()]
            ),
            at(-1280, 300, 600, 200),
            "far left: the left monitor is the nearer one"
        );
        assert_eq!(
            place_subtitles(
                Some(at(5000, 300, 600, 200)),
                (600, 200),
                &[primary(), left_monitor(), right_monitor()]
            ),
            at(3840 - 600, 300, 600, 200),
            "far right: the right monitor, not the first"
        );
        assert_eq!(
            place_subtitles(Some(at(500, 5000, 600, 200)), (600, 200), &[primary()]),
            at(500, 1040 - 200, 600, 200),
            "below"
        );
        assert_eq!(
            place_subtitles(Some(at(500, -3000, 600, 200)), (600, 200), &[primary()]),
            at(500, 0, 600, 200),
            "above"
        );
    }

    #[test]
    fn a_partly_visible_placement_goes_to_the_area_it_overlaps_most_and_is_pulled_inside() {
        // T-309 Acceptance 1: the rule of `place_indicator` for a window that straddles
        // two monitors or an edge. Bite: always the first area, or the one holding the
        // top-left corner; a clamp of only one axis; an unchanged position; a size change.
        let areas = [primary(), right_monitor()];
        assert_eq!(
            place_subtitles(Some(at(1820, 100, 320, 96)), (600, 200), &areas),
            at(1920, 100, 320, 96),
            "100 px on the primary, 220 on the right one"
        );
        assert_eq!(
            place_subtitles(Some(at(1700, 100, 320, 96)), (600, 200), &areas),
            at(1600, 100, 320, 96),
            "220 px on the primary, 100 on the right one"
        );
        let areas = [primary()];
        for (stored, want, edge) in [
            (at(1800, 100, 320, 96), at(1600, 100, 320, 96), "right"),
            (at(-100, 100, 320, 96), at(0, 100, 320, 96), "left"),
            (at(500, -50, 320, 96), at(500, 0, 320, 96), "top"),
            (
                at(500, 1000, 320, 96),
                at(500, 1040 - 96, 320, 96),
                "bottom",
            ),
            (
                at(1900, 1030, 320, 96),
                at(1600, 1040 - 96, 320, 96),
                "both axes",
            ),
        ] {
            assert_eq!(
                place_subtitles(Some(stored), (600, 200), &areas),
                want,
                "{edge}"
            );
        }
    }

    #[test]
    fn a_placement_fully_inside_any_area_is_returned_unchanged_with_its_size() {
        // T-309 Acceptance 1 ("stored and fully inside one area: returned unchanged"),
        // a monitor other than the primary included. The default size passed is another
        // one: a stored placement never takes it. Bite: a rewrite of a valid position, a
        // clamp to (0, 0).. that drops a monitor left of the primary, the size replaced
        // by the default or by the area's.
        let areas = [primary(), left_monitor(), right_monitor()];
        for p in [
            at(0, 0, 280, 96),
            at(100, 200, 1920 - 100, 1040 - 200),
            at(1920 - 280, 1040 - 96, 280, 96),
            at(1, 1, 1919, 1039),
            at(-1280, 0, 1280, 1024),
            at(-700, 500, 600, 200),
            at(-1, 1023, 1, 1),
            at(1920, 0, 1920, 1080),
            at(3500, 900, 320, 96),
            at(3839, 1079, 1, 1),
        ] {
            assert_eq!(place_subtitles(Some(p), (280, 96), &areas), p, "{p:?}");
        }
    }

    #[test]
    fn a_size_larger_than_the_chosen_area_is_limited_to_it_and_the_window_is_fully_inside() {
        // T-309 Acceptance 1, failure branch (decision #541: a saved size larger than
        // the monitor shrinks to fit, "fully visible"). Bite: the size kept (part of the
        // window stays off screen, as `place_indicator` pins it), the size limited to
        // the primary while another area was chosen, a fitting size changed, a panic on
        // an inverted clamp range.
        let areas = [primary()];
        assert_eq!(
            place_subtitles(Some(at(500, 500, 3000, 2000)), (600, 200), &areas),
            at(0, 0, 1920, 1040),
            "both dimensions"
        );
        assert_eq!(
            place_subtitles(Some(at(100, 100, 2500, 300)), (600, 200), &areas),
            at(0, 100, 1920, 300),
            "only the width"
        );
        assert_eq!(
            place_subtitles(Some(at(100, 100, 300, 2000)), (600, 200), &areas),
            at(100, 0, 300, 1040),
            "only the height"
        );
        assert_eq!(
            place_subtitles(
                Some(at(500, 500, 280, 96)),
                (280, 96),
                &[wa(10, 20, 110, 70)]
            ),
            at(10, 20, 100, 50),
            "a tiny area"
        );
        // The limit is the chosen area's, not the primary's: the window overlaps the
        // left monitor most (990 000 px against 360 000) although 1500 fits the primary.
        assert_eq!(
            place_subtitles(
                Some(at(-1100, 100, 1500, 900)),
                (600, 200),
                &[primary(), left_monitor()]
            ),
            at(-1280, 100, 1280, 900),
            "limited to the left monitor"
        );
        // A size that fits is never changed, moved or not, and never the default's.
        assert_eq!(
            place_subtitles(Some(at(1900, 1000, 100, 50)), (600, 200), &[primary()]),
            at(1820, 990, 100, 50)
        );
        assert_eq!(
            place_subtitles(Some(at(1, 1, 1919, 1039)), (600, 200), &[primary()]),
            at(1, 1, 1919, 1039)
        );
    }

    #[test]
    fn no_placement_gives_the_bottom_centre_of_the_primary_area_with_a_16_px_inset() {
        // T-309 Acceptance 1 (decision #541): no placement -> the size is the default,
        // x centred in the primary (first) work area, the bottom edge 16 px above the
        // area's bottom, then clamped. Bite: the top-right default of `place_indicator`,
        // (0, 0), no inset, the inset measured from the screen's bottom instead of the
        // work area's, the second monitor, a default size changed when it fits.
        assert_eq!(
            place_subtitles(None, (600, 200), &[primary()]),
            at(660, 824, 600, 200),
            "1920x1040: x = (1920 - 600) / 2, y = 1040 - 16 - 200"
        );
        assert_eq!(
            place_subtitles(None, (600, 200), &[wa(0, 40, 1600, 900), left_monitor()]),
            at(500, 684, 600, 200),
            "the first entry is the primary, and it does not start at 0,0: x = 500, y = 900 - 16 - 200"
        );
        assert_eq!(
            place_subtitles(None, (600, 200), &[wa(-1280, 100, 0, 1124), primary()]),
            at(-940, 908, 600, 200),
            "a primary left of the origin, centred in its own coordinates: x = -1280 + 340, y = 1124 - 16 - 200"
        );
        assert_eq!(
            place_subtitles(None, (600, 200), &[primary(), right_monitor()]),
            at(660, 824, 600, 200),
            "the primary, not the taller second monitor"
        );
        // The default size larger than the primary: limited to it, then placed.
        assert_eq!(
            place_subtitles(None, (3000, 2000), &[primary()]),
            at(0, 0, 1920, 1040)
        );
        assert_eq!(
            place_subtitles(None, (2500, 300), &[primary()]),
            at(0, 724, 1920, 300)
        );
        assert_eq!(
            place_subtitles(None, (600, 1100), &[primary()]),
            at(660, 0, 600, 1040)
        );
        // A height that leaves no room for the inset: the size is kept, y clamped to 0.
        assert_eq!(
            place_subtitles(None, (600, 1030), &[primary()]),
            at(660, 0, 600, 1030)
        );
    }

    #[test]
    fn extreme_sizes_and_coordinates_do_not_overflow_or_panic() {
        // T-309 Investigation "Numbers": u32 sizes (a hand-edited file) and i32
        // coordinates are converted with saturation and computed in i64. Bite: an `as`
        // wrap of u32::MAX to -1 (a "fitting" size, a window off screen), an i32
        // addition that overflows (a panic in debug, a wrapped position otherwise).
        let areas = [primary()];
        assert_eq!(
            place_subtitles(
                Some(at(i32::MIN, i32::MIN, u32::MAX, u32::MAX)),
                (600, 200),
                &areas
            ),
            at(0, 0, 1920, 1040)
        );
        assert_eq!(
            place_subtitles(
                Some(at(i32::MAX, i32::MAX, u32::MAX, u32::MAX)),
                (600, 200),
                &areas
            ),
            at(0, 0, 1920, 1040)
        );
        assert_eq!(
            place_subtitles(Some(at(i32::MIN, i32::MIN, 1, 1)), (600, 200), &areas),
            at(0, 0, 1, 1)
        );
        assert_eq!(
            place_subtitles(Some(at(i32::MAX, 0, 1, 1)), (600, 200), &areas),
            at(1919, 0, 1, 1)
        );
        assert_eq!(
            place_subtitles(Some(at(0, i32::MAX, 1, 1)), (600, 200), &areas),
            at(0, 1039, 1, 1)
        );
        assert_eq!(
            place_subtitles(None, (u32::MAX, u32::MAX), &areas),
            at(0, 0, 1920, 1040)
        );
        assert_eq!(
            place_subtitles(None, (u32::MAX, 1), &areas),
            at(0, 1023, 1920, 1)
        );
        assert_eq!(
            place_subtitles(None, (2, u32::MAX), &areas),
            at(959, 0, 2, 1040)
        );
    }

    #[test]
    fn every_placement_ends_fully_inside_one_area_and_placing_it_again_changes_nothing() {
        // T-309 analysis invariant 1, not the cases: for a grid of stored placements
        // around and beyond two monitors and several sizes (a fitting one, 1x1, one
        // larger than every area, one that fits the left monitor exactly), the result
        // lies wholly inside one work area, and placing the result again returns it.
        // The default lies inside the primary. Bite: any clamp that leaves a corner off
        // screen, a size limit that leaves the window straddling, a rule that oscillates.
        let areas = [primary(), left_monitor()];
        let Some(first) = areas.first() else {
            panic!("no areas");
        };
        for size in [(320, 96), (600, 200), (1, 1), (2000, 1100), (1280, 1024)] {
            for x in (-3000..=3000).step_by(137) {
                for y in (-1500..=2500).step_by(113) {
                    let p = place_subtitles(Some(at(x, y, size.0, size.1)), size, &areas);
                    assert!(
                        inside_one(p, &areas),
                        "({x}, {y}, {size:?}) -> {p:?} is off every monitor"
                    );
                    assert_eq!(
                        place_subtitles(Some(p), size, &areas),
                        p,
                        "({x}, {y}, {size:?}) -> {p:?}"
                    );
                }
            }
            let d = place_subtitles(None, size, &areas);
            assert!(inside(d, first), "the default {d:?} is off the primary");
            assert_eq!(place_subtitles(Some(d), size, &areas), d);
        }
    }

    #[test]
    fn for_a_size_that_fits_the_position_is_the_one_of_place_indicator() {
        // T-309 analysis invariant 1: both window kinds choose the area by one shared
        // rule. With a size that fits every area the subtitles window lands exactly
        // where `place_indicator` puts a window of that size, and keeps its size.
        // Bite: a second chooser for the subtitles window (always the first area, the
        // nearest by centre, a tie to the later entry), a clamp that moves the window
        // further than the least.
        let sets = [
            vec![primary()],
            vec![primary(), left_monitor()],
            vec![primary(), left_monitor(), right_monitor()],
            vec![primary(), right_monitor()],
            vec![wa(0, 40, 1600, 900), left_monitor()],
        ];
        for areas in &sets {
            for x in (-3000..=3000).step_by(61) {
                for y in (-1500..=2500).step_by(53) {
                    let got = place_subtitles(Some(at(x, y, 320, 96)), (600, 200), areas);
                    let indicator =
                        place_indicator(Some(IndicatorPosition { x, y }), (320, 96), areas);
                    assert_eq!(
                        (got.x, got.y),
                        (indicator.x, indicator.y),
                        "areas {areas:?}, ({x}, {y}) -> {got:?} against {indicator:?}"
                    );
                    assert_eq!((got.width, got.height), (320, 96));
                }
            }
        }
    }

    #[test]
    fn an_empty_area_list_returns_the_stored_placement_or_the_origin_with_the_default_size() {
        // T-309 Investigation: as `place_indicator` - nothing to clamp to. Bite: a
        // panic, a size limited to 0, the stored placement rewritten.
        let stored = at(-700, 500, 3000, 2000);
        assert_eq!(place_subtitles(Some(stored), (600, 200), &[]), stored);
        assert_eq!(place_subtitles(None, (600, 200), &[]), at(0, 0, 600, 200));
    }

    // ---- T-126: the indicator's own model ----

    fn kinds(list: &WarningList) -> Vec<(u32, WarningKind)> {
        list.items(UiLanguage::En)
            .into_iter()
            .map(|w| (w.id, w.kind))
            .collect()
    }

    #[test]
    fn every_constructor_carries_the_language_it_is_given() {
        // T-204: the field cannot drift from the texts rendered in the same language.
        // Bite: a fixed language, `idle` or `recording` ignoring its argument.
        for lang in [UiLanguage::En, UiLanguage::Ru] {
            assert_eq!(IndicatorState::idle(lang).lang, lang);
            for visible in [true, false] {
                let state = IndicatorState::recording(lang, visible, Vec::new());
                assert_eq!(state.lang, lang);
                if visible {
                    assert_eq!(state.reminder_text, text(lang, INDICATOR_REMINDER, &[]));
                }
            }
        }
        assert_ne!(
            IndicatorState::idle(UiLanguage::En),
            IndicatorState::idle(UiLanguage::Ru)
        );
    }

    #[test]
    fn ids_start_at_1_and_follow_the_raise_order() {
        let mut list = WarningList::new();
        assert_eq!(list.raise(CallWarning::MicChanged), Some(1));
        assert_eq!(list.raise(CallWarning::CantHearYou), Some(2));
        assert_eq!(
            kinds(&list),
            vec![(1, WarningKind::MicChanged), (2, WarningKind::CantHearYou)]
        );
    }

    #[test]
    fn a_listed_warning_is_not_added_again_but_the_other_track_is() {
        // Bite: a duplicate per raise; the two lost tracks merged into one entry.
        let mut list = WarningList::new();
        assert_eq!(
            list.raise(CallWarning::TrackLost {
                track: Track::System
            }),
            Some(1)
        );
        assert_eq!(
            list.raise(CallWarning::TrackLost {
                track: Track::System
            }),
            None
        );
        assert_eq!(
            list.raise(CallWarning::TrackLost { track: Track::Mic }),
            Some(2)
        );
        assert_eq!(list.items(UiLanguage::En).len(), 2);
    }

    #[test]
    fn dismiss_removes_by_id_and_the_next_raise_gets_a_new_id() {
        // Bite: dismiss by kind; a dismiss of an unknown id answering true; an id reused.
        let mut list = WarningList::new();
        let a = list.raise(CallWarning::MicChanged);
        let b = list.raise(CallWarning::LowDisk);
        assert_eq!((a, b), (Some(1), Some(2)));
        assert!(!list.dismiss(7), "unknown");
        assert!(list.dismiss(1));
        assert!(!list.dismiss(1), "already gone");
        assert_eq!(kinds(&list), vec![(2, WarningKind::LowDisk)]);
        assert_eq!(list.raise(CallWarning::MicChanged), Some(3));
        assert_eq!(
            kinds(&list),
            vec![(2, WarningKind::LowDisk), (3, WarningKind::MicChanged)]
        );
    }
}
