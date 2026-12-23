# Quickstart: Call Mode 1b — Live Subtitles

How to check this feature once its tasks are done. Shapes are in [contracts/](contracts/), rules in [data-model.md](data-model.md). Test names follow the planned modules.

## Linux host

```sh
scripts/tw-test core call::subtitles::cutter   # pause 600 ms, 10 s, breaks, no join across a gap, detector fallback
scripts/tw-test core call::subtitles::queue    # 2 in flight (local server: 1) + 3 waiting, "skipped", engine change on waiting phrases
scripts/tw-test core call::subtitles::board    # limit, order, shared marks, one waiting mark, late and empty answers
scripts/tw-test core call::session             # toggles, last combination, 4 h rules, warnings moving, refusals
scripts/tw-test core settings                  # 1a file → Record only; new install → both
scripts/tw-test core diag                      # new lines; planted text, key, host and device name never appear
pnpm test -- src/lib/callSubtitles
pnpm e2e -- e2e/call-subtitles.spec.ts e2e/settings-calls.spec.ts
make check
```

Expected: all green. Two tests carry the main promises:

- **The recording is untouched**: the same WAV call recorded with Subtitles off, on, toggled, and with an engine that never answers gives identical audio files.
- **Nothing on disk**: a WAV call with only Subtitles on and a planted answer leaves no new file, and the planted words are not in the log.

## Windows CI

1. The `call-subtitles` window: style bits, never foreground after show, update, move and resize.
2. Phrase cutting with the real Silero model: speech gives phrases; silence and music without vocals give none (SC-004). The time per detection step is printed and compared with the 50 ms budget.
3. A WAV call through a local mock server to a view with lines.
4. Install smoke: the census is unchanged.

## Owner's PC

Needs a real call, the cloud engine of NFR-13 and a connection of at least 20 Mbit/s.

| Check | Expected |
|---|---|
| Read a call of 100 or more phrases | from the log, ≥ 90 % of phrases have `shown_ms` ≤ 4000; failed and skipped count as late; empty and discarded don't count (SC-001, SC-002) |
| Turn the network off for 30 s while recording | every lost phrase is marked; subtitles come back by themselves; the recording has no gap (SC-003) |
| Type in an editor during 20 new lines | no keystroke lost (SC-006) |
| Same, over a full-screen call | the window stays visible and doesn't take focus |
| Drag, resize, unplug the monitor, restart | the window returns to a visible place with its size |
| Click-through on, then a warning | clicks reach the app below; the dismiss control works |
| Unmute after listening to the other party for 60 s | a silence warning appears in the subtitle window and stays until dismissed |
| `wer` example, mode `subtitles`, on the test recordings | the final's error rate is no higher than the subtitles' (SC-007) |
