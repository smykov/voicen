//! T-303 (T001, decisions #509): the hidden launch argument `--subtitles-trial` is read by the
//! one argv parser `LaunchArgs::parse` into the new field `LaunchArgs::subtitles_trial: bool`,
//! and `second_launch_action` does not read it (a launch with only the flag falls to the
//! existing `FrontSettings`; the owner steps say "quit Voicen first").
//!
//! A file of its own: until the field exists this one does not compile (the unknown field is
//! the red), and the other tests of the crate stay runnable.

use std::ffi::OsString;

use voicen_core::settings::gate::{
    second_launch_action, CallSwitch, LaunchArgs, SecondLaunchAction,
};

const EXE: &str = r"C:\Program Files\Voicen\voicen.exe";
const FLAG: &str = "--subtitles-trial";

#[test]
fn the_flag_is_read_exactly_at_any_position_and_only_that_spelling() {
    // Bite: `subtitles_trial` never set (constant false), always set (constant true), a prefix
    // or case-insensitive match, `--subtitles-trial=1` read as the flag, the flag read only at
    // a fixed position (argv[1]).
    let yes: Vec<(&str, Vec<&str>)> = vec![
        ("flag only", vec![EXE, FLAG]),
        ("argv[0] position", vec![FLAG]),
        ("after autostart", vec![EXE, "--autostart", FLAG]),
        ("before call", vec![EXE, FLAG, "--call", "record"]),
        ("after call record", vec![EXE, "--call", "record", FLAG]),
        ("repeated", vec![EXE, FLAG, FLAG]),
    ];
    for (label, argv) in yes {
        assert!(
            LaunchArgs::parse(argv.iter().copied()).subtitles_trial,
            "row {label}: the flag is missed"
        );
    }
    let no: Vec<(&str, Vec<&str>)> = vec![
        ("empty argv", vec![]),
        ("exe only", vec![EXE]),
        ("autostart only", vec![EXE, "--autostart"]),
        ("call record only", vec![EXE, "--call", "record"]),
        ("embedding only", vec![EXE, "-Embedding"]),
        ("upper case", vec![EXE, "--SUBTITLES-TRIAL"]),
        ("mixed case", vec![EXE, "--Subtitles-Trial"]),
        ("with value", vec![EXE, "--subtitles-trial=1"]),
        (
            "prefix of a longer word",
            vec![EXE, "--subtitles-trial-later"],
        ),
        ("suffix added", vec![EXE, "--subtitles-trials"]),
        ("one dash", vec![EXE, "-subtitles-trial"]),
        ("no dashes", vec![EXE, "subtitles-trial"]),
        ("trailing space", vec![EXE, "--subtitles-trial "]),
        ("shorter", vec![EXE, "--subtitles"]),
    ];
    for (label, argv) in no {
        assert!(
            !LaunchArgs::parse(argv.iter().copied()).subtitles_trial,
            "row {label}: read as the flag"
        );
    }
}

#[test]
fn the_flag_changes_no_other_field_and_other_arguments_do_not_set_it() {
    // The other fields are what they are without the flag (the parser's one pass keeps
    // `--autostart`, `--call` and `-Embedding` as they are). Bite: a flag that consumes the
    // next argument, resets or sets another field.
    let plain = LaunchArgs::parse([EXE, "--autostart", "--call", "record", "-Embedding"]);
    let with_flag = LaunchArgs::parse([EXE, FLAG, "--autostart", "--call", "record", "-Embedding"]);
    assert!(!plain.subtitles_trial);
    assert!(with_flag.subtitles_trial);
    assert_eq!(
        LaunchArgs {
            subtitles_trial: false,
            ..with_flag
        },
        plain,
        "the flag changed a field other than its own"
    );
    assert_eq!(with_flag.call, Some(CallSwitch::Record));
    // A flag as the value of `--call` is that value (`Unknown`) and, like `--autostart` there
    // (T-121 I5), still seen by the scan.
    let swallowed = LaunchArgs::parse([EXE, "--call", FLAG]);
    assert_eq!(swallowed.call, Some(CallSwitch::Unknown));
    assert!(swallowed.subtitles_trial, "the scan sees every argument");
}

#[test]
fn the_default_has_the_flag_off_and_owned_and_os_strings_are_read_too() {
    assert!(!LaunchArgs::default().subtitles_trial);
    let owned: Vec<String> = [EXE, FLAG].iter().map(|a| a.to_string()).collect();
    assert!(
        LaunchArgs::parse(&owned).subtitles_trial,
        "Vec<String> by ref"
    );
    let os: Vec<OsString> = owned.iter().map(OsString::from).collect();
    assert!(LaunchArgs::parse(os).subtitles_trial, "OsString");
}

#[test]
fn second_launch_action_is_the_same_with_and_without_the_flag() {
    // #509: `second_launch_action` is unchanged and does not read the field. Every argv class
    // gives the same answer with the flag added; a launch with only the flag falls to
    // `FrontSettings` (the running Voicen brings Settings to the front, no trial window).
    // Bite: the flag mapped to `TrayOnly` or to a new action, the flag making `--call record`
    // or `--autostart` lose.
    let bases: Vec<(&str, Vec<&str>, SecondLaunchAction)> = vec![
        ("plain", vec![EXE], SecondLaunchAction::FrontSettings),
        (
            "autostart",
            vec![EXE, "--autostart"],
            SecondLaunchAction::TrayOnly,
        ),
        (
            "embedding",
            vec![EXE, "-Embedding"],
            SecondLaunchAction::TrayOnly,
        ),
        (
            "call record",
            vec![EXE, "--call", "record"],
            SecondLaunchAction::StartCallRecord,
        ),
        (
            "call bogus",
            vec![EXE, "--call", "bogus"],
            SecondLaunchAction::TrayOnly,
        ),
        (
            "call record + autostart",
            vec![EXE, "--call", "record", "--autostart"],
            SecondLaunchAction::StartCallRecord,
        ),
    ];
    for (label, base, want) in bases {
        let without = LaunchArgs::parse(base.iter().copied());
        assert!(!without.subtitles_trial, "row {label}: premise");
        assert_eq!(second_launch_action(&without), want, "row {label}: premise");
        let mut with: Vec<&str> = base.clone();
        with.push(FLAG);
        let with = LaunchArgs::parse(with);
        assert!(with.subtitles_trial, "row {label}: premise");
        assert_eq!(
            second_launch_action(&with),
            want,
            "row {label}: the flag changed the second-launch decision"
        );
    }
    let only = LaunchArgs::parse([EXE, FLAG]);
    assert_eq!(
        second_launch_action(&only),
        SecondLaunchAction::FrontSettings,
        "a launch with only the flag"
    );
}
