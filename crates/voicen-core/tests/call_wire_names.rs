//! T-250 (T-125 r2#1): the wire names of `DeviceCause`, `PassMode`, `StopReason` and
//! `FailReason` have one spelling. serde's `rename_all` gives them; the `as_str` of each
//! type (like `Track::as_str`) is what the diag log writes. This pins the second to the
//! first for every variant, so a rename changed in one place alone turns it red.
//!
//! A file of its own: until `as_str` exists this one does not compile, and the other
//! tests of `tests/call_events.rs` stay runnable.

use voicen_core::call::{DeviceCause, FailReason, PassMode, StopReason};

/// Every variant once. Each match is exhaustive: a new variant does not compile until
/// it is listed here.
fn device_causes() -> Vec<DeviceCause> {
    let all = vec![
        DeviceCause::DefaultOutputChanged,
        DeviceCause::MicLost,
        DeviceCause::MicDefaultChanged,
        DeviceCause::TrackLost,
        DeviceCause::Reopened,
        DeviceCause::NoDevice,
    ];
    for v in &all {
        match v {
            DeviceCause::DefaultOutputChanged
            | DeviceCause::MicLost
            | DeviceCause::MicDefaultChanged
            | DeviceCause::TrackLost
            | DeviceCause::Reopened
            | DeviceCause::NoDevice => {}
        }
    }
    all
}

fn pass_modes() -> Vec<PassMode> {
    let all = vec![PassMode::Timed, PassMode::Timeless];
    for v in &all {
        match v {
            PassMode::Timed | PassMode::Timeless => {}
        }
    }
    all
}

fn stop_reasons() -> Vec<StopReason> {
    let all = vec![
        StopReason::User,
        StopReason::Hotkey,
        StopReason::Exit,
        StopReason::SystemEnd,
        StopReason::Sleep,
        StopReason::MaxLength,
        StopReason::LowDisk,
        StopReason::StorageError,
    ];
    for v in &all {
        match v {
            StopReason::User
            | StopReason::Hotkey
            | StopReason::Exit
            | StopReason::SystemEnd
            | StopReason::Sleep
            | StopReason::MaxLength
            | StopReason::LowDisk
            | StopReason::StorageError => {}
        }
    }
    all
}

fn fail_reasons() -> Vec<FailReason> {
    let all = vec![
        FailReason::Key,
        FailReason::Network,
        FailReason::Timeout,
        FailReason::Provider,
        FailReason::Storage,
        FailReason::EngineNotSetUp,
    ];
    for v in &all {
        match v {
            FailReason::Key
            | FailReason::Network
            | FailReason::Timeout
            | FailReason::Provider
            | FailReason::Storage
            | FailReason::EngineNotSetUp => {}
        }
    }
    all
}

fn serde_name<T: serde::Serialize>(v: &T) -> serde_json::Value {
    serde_json::to_value(v).unwrap_or_else(|e| panic!("serialize: {e}"))
}

#[test]
fn as_str_is_the_serde_wire_name_of_every_variant() {
    // Bite: one `rename`/`rename_all` changed without the `as_str` arm (or the reverse).
    for v in device_causes() {
        assert_eq!(serde_name(&v), v.as_str(), "DeviceCause::{v:?}");
    }
    for v in pass_modes() {
        assert_eq!(serde_name(&v), v.as_str(), "PassMode::{v:?}");
    }
    for v in stop_reasons() {
        assert_eq!(serde_name(&v), v.as_str(), "StopReason::{v:?}");
    }
    for v in fail_reasons() {
        assert_eq!(serde_name(&v), v.as_str(), "FailReason::{v:?}");
    }
}
