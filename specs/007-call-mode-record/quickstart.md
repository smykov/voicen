# Quickstart: Call Mode 1a — Record and Read

How to exercise this feature once its tasks are implemented. Commands follow `CLAUDE.md`: Rust runs only in Docker through `scripts/tw-run core`, and the app itself runs only on Windows. Formats and shapes are in [contracts/](contracts/), and entities in [data-model.md](data-model.md).

## Linux host

```sh
make core-image                                                   # after cmake is added to docker/rust.Dockerfile (approved, decisions #186)
scripts/tw-test core call::session    # toggles, refusals, single session, stop reasons, FR-019
scripts/tw-test core call::capture    # timeline: ±50 ppm → ≤ 20 ms at minute 60, gaps, silence fill, FR-013
scripts/tw-test core call::codec      # Ogg Opus write, ≤ 40 MB/h for 2 tracks, truncated-tail read
scripts/tw-test core call::storage    # meta.json states, recovery, damaged, disk thresholds, write failures, delete
scripts/tw-test core call::final_pass # chunker at pauses / hard 120 s / silence not sent; verbose_json → json (wiremock)
scripts/tw-test core call::transcript # merge, schema 1 validate, Markdown, renames
scripts/tw-test core diag             # new log lines: no text, titles, paths, hosts, friendly names
pnpm test -- src/lib/calls src/lib/callIndicator
pnpm e2e -- e2e/calls.spec.ts e2e/call-indicator.spec.ts e2e/settings-calls.spec.ts
make licenses && make check                                       # notices current; the gate
```

Expected: all green. The privacy test runs a whole WAV-sourced call with a planted transcript (`"secret words 123"`), a planted title, a planted speaker name and a planted device friendly name. It asserts 0 occurrences in the temp log folder (SC-009).

## Windows CI runner (pushes to `main`, `wip/**`, `v*`)

The `windows` job log shows, in order:

1. `cargo test --workspace --exclude voicen`, including `SpeechSpans` on the fetched Silero model.
2. `cargo test -p voicen` with `tests/call_*.rs`: the WAV chain to a transcript, notifier register/unregister, the device-less loopback refusal, and the indicator style bits.
3. `crt-imports.sh` and `opus-cmake-cache.sh` green (libopus `/MT`).
4. Install smoke: `call_requested source=switch`, then `call_refused part=system reason=no_device` (FR-043); the app is still running; no call folder; window census unchanged.
5. Uninstall `/S`: the planted `calls\2026-01-01_000000` survives. After a reinstall, `/S /PURGECALLS` removes it, and the folder in a non-default root survives.

## Owner's manual checks on Windows (`verify_exception` where no kit adapter exists)

1. **First call** (SC-001): with the API engine set up, press Ctrl+Alt+R during a Telegram Desktop call and talk for 5 min with headphones, then press Ctrl+Alt+R again. Expected:
   - "Call saved — transcribing", then "Transcript ready" → Open;
   - lines from Me and Other party in the Calls window.
2. **Indicator**:
   - it appears without taking focus from the call app;
   - the reminder and hint show for 10 s;
   - drag it, restart, and it reappears where you left it;
   - Stop works;
   - it stays above a full-screen meeting window.
3. **Device switches**: during a recording, switch the default output (speakers → headset) and unplug the USB microphone. Expected:
   - the indicator warns;
   - the audio continues with gaps ≤ 2 s;
   - `meta.json` lists the changes;
   - the log has `call_device` lines with endpoint ids only.
4. **Crash recovery** (SC-005): end `voicen.exe` in Task Manager at minute N. On the next start the call shows "Recovered after a crash" with ≥ N min − 10 s of audio. Transcribe it.
5. **Shutdown during a call**: sign out while recording. After sign-in the call is Queued and transcribes by itself.
6. **Sleep**: close the lid while recording. On wake: "Recording stopped: sleep"; the call is saved.
7. **SC-003**: for a 60-min call, stop → "Transcript ready" ≤ 5 min. Measure it from the log's `final_finished ms=` with OpenAI `whisper-1` and with Groq `whisper-large-v3-turbo`.
8. **WER** (SC-004, FR-047): Rust runs only in the `core` image, and `scripts/tw-run` mounts only the repository and forwards no variable, so the key, base URL, model and data set go through its `TW_DOCKER_ARGS` hook. Read `VOICEN_WER_KEY` (required: the example refuses to run without it, exit 2) with `read -rs`, so it is neither echoed nor kept in shell history, set (for Groq) `VOICEN_WER_BASE_URL` / `VOICEN_WER_MODEL` in your shell and `export` them, then forward them **by name only** (the key never appears on a command line) and mount the set read-only at `/data` (absolute path without spaces):
   ```sh
   read -rs VOICEN_WER_KEY
   export VOICEN_WER_KEY VOICEN_WER_BASE_URL VOICEN_WER_MODEL
   TW_DOCKER_ARGS="-e VOICEN_WER_KEY -e VOICEN_WER_BASE_URL -e VOICEN_WER_MODEL -v <set-dir>:/data:ro" \
     scripts/tw-run core -- cargo run -p voicen-core --example wer -- librispeech /data
   ```
   English: `<set-dir>` is the extracted `LibriSpeech/test-clean` with WAVs next to the FLACs, scored on the pinned manifest subset (≥ 30 min, #185). Check the archive first with `md5sum` on the host and `TW_DOCKER_ARGS="-v <archive-dir>:/data:ro" scripts/tw-run core -- cargo run -p voicen-core --example wer -- verify-archive /data/test-clean.tar.gz`. Russian: the same command with `-v <pairs-dir>:/data:ro` and `pairs /data ru` on the owner's 2 × 10-min calls (`<name>.wav` + `<name>.txt`). The FLAC→WAV preparation (`ffmpeg`, on the host) and the defaults are in the example's header (`crates/voicen-core/examples/wer.rs`). Both sets go through the final pass with energy spans (one item per LibriSpeech `<spk>-<ch>` group or pairs file; T-163, #252) and stay outside the repository; the output is ids, counts, the pass mode and chunk count only. Expected: ≤ 10 % EN, ≤ 15 % RU.
9. **Uninstall**, once in English and once in Russian. The question is asked only if the folder exists, and a build before T-128 writes no `calls\`, so plant it first: create `%LOCALAPPDATA%\Voicen\calls\2026-01-01_000000\meta.json` with any fake content. The uninstaller's language is the `Installer Language` value under `HKCU\Software\<publisher>\Voicen` (find the value with regedit's Find): set it to `1033` for English, `1049` for Russian, or install on a Windows display language of that kind.
   - **English** (`1033`): Settings → Apps → Voicen → Uninstall. The data question comes first (default Yes); the calls question follows in English, names the folder, and has No as the default. Answer No: `meta.json` is still present.
   - **Russian** (`1049`): install again, check that `meta.json` is still there and set the value, then uninstall the same way. Both questions are in Russian. Answer No to the calls question: `meta.json` is still present. Uninstall a third time (install first) and answer Yes: `calls\` is gone.
   - Record the result of both languages as a `kind: manual` verify record; it is what `DONE` waits for.
10. **NFR-19 short set** (SC-011): the owner's call apps and headset per requirements NFR-19.
