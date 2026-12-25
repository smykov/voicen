# Feature Specification: Call Mode 1b — Live Subtitles

**Feature Branch**: `008-call-live-subtitles` (spec directory; work happens on `main` per project rules)

**Created**: 2026-12-23

**Status**: Ready for planning. Roast rounds 1 and 2 ([reviews/1.md](reviews/1.md), [reviews/2.md](reviews/2.md)) are worked in and all their questions are answered by the owner (decisions #455-#464); round 2 asked for no third round. The answers from the roast of the plan and tasks are worked in too (decisions #466-#471)

**Input**: `/speckit-specify` was started without a description; the subject is the next increment of the approved requirements: "Call mode, increment 1b 'Subtitles': during a call, show both sides' speech as text in a small window on top of the screen, with or without recording the call. Not in 1b: diarization (1c), quick final, summaries and the local default engine (1d)."

**Source requirements** (`docs/requirements.md` v7, decisions #183): the §3 increment row "1b — Subtitles": FR-53…FR-59, FR-66; NFR-13 (subtitles); FR-60's comparison of the final with the subtitles (r3#21). Also the subtitle parts of requirements delivered for recording in 1a: FR-15, FR-30…FR-33, FR-36, FR-37, FR-39, FR-45, FR-46, FR-51, FR-67, FR-80, FR-82, FR-84; NFR-02, NFR-04, NFR-15, NFR-16, NFR-19, NFR-22; §2 success criterion 3. Owner decisions honoured: #162 (subtitles never use the diarizing engine), #164 (subtitles-only writes nothing), #165 (consent), #167 (two toggles), #175–#177 (speech detection, phrase cutting), #235 with #301 (subtitle window), #254 (the real subtitles state is recorded), #440 (measured provider).

**Prerequisites**: spec 007 (1a) is delivered: the call session, two-track capture, indicator, final pass and Calls window. The owner's 1a check on a real PC (T-159) comes later and blocks neither planning nor code; the accepted consequence is that a capture defect of 1a may first show up through the subtitles (decisions #471).

**Not in 1b** (requirements §3): telling apart several people on one track (FR-62, FR-74; 1c); the built-in engine for subtitles and its separate process (decisions #453), the local default engine, echo handling, quick final from subtitles, summaries, playback, auto-delete (FR-43, FR-44, FR-61, FR-68…FR-70, FR-78, FR-79, NFR-14, NFR-20; 1d); word-by-word partial text and streaming engines (ADR-005); translation (decisions #166).

## Clarifications

### Session 2026-12-23

- Q: Is the built-in engine offered for subtitles already in 1b? → A: No, only from 1d, when it runs in a separate process; 1b offers API engines, in the cloud or on a local server (decisions #453)
- Q: Does a forgotten Subtitles-only session end by itself? → A: Yes, after 4 h with a notice, the same limit as a recording (decisions #454)
- Q: Which engines can be chosen for subtitles and for the final? → A: Either of the two already set up for dictation, the API engine or the local server, for both uses (decisions #455)
- Q: How are late and lost phrases shown? → A: A phrase takes its place with a waiting mark; consecutive failures of one track share one mark with a count (decisions #456)
- Q: What does the first hotkey press start after updating from 1a? → A: Record only; both toggles only on new installs (decisions #457)
- Q: Both are on and the recording reaches 4 h: what happens to Subtitles? → A: Both end (decisions #458)
- Q: Which controls does the subtitle window have? → A: One, to turn Subtitles off (decisions #459)
- Q: Which speech language do subtitles use? → A: The dictation setting, as the final does (decisions #460)
- Q: Does the window show a phrase's language? → A: No (decisions #461)
- Q: What if resizing can't work without taking focus? → A: The size is set in settings and the window is only dragged (decisions #462)
- Q: Do phrases still being recognised use up the 2–4 lines? → A: No; each track shows at most one waiting mark on top of the limit, and every text or failure mark is shown when it arrives, even if late (decisions #463)
- Q: What does the hotkey start next time, if the toggles changed during the last session? → A: Everything that was on at some time in that session (decisions #464)
- Q: Record was refused and Subtitles started: what does the next hotkey press do? → A: It tries both again; the refusal is shown and not remembered (decisions #466)
- Q: The final pass and Subtitles use one local server at the same time: who goes first? → A: Subtitles; the pass sends nothing new until Subtitles is off, then resumes by itself (decisions #467)
- Q: What if the speech detector's native code crashes? → A: The app may close; the risk is accepted, the recording is recovered at the next start (decisions #468)
- Q: What does the tray show with only Subtitles on? → A: The usual icon with the tooltip "Subtitles are on" (decisions #469)
- Q: Where is a new cloud host announced when a final pass runs in the background? → A: In a Windows notification, before the first upload (decisions #470)

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Read what both sides say during the call (Priority: P1)

The user is on a call and misses a sentence. A small window on top of the screen shows the last lines of both sides, marked "Me" and "Other party", a few seconds after they were spoken.

**Why this priority**: This is the increment. Everything else supports it.

**Independent Test**: Feed two recorded tracks with known phrases, turn Subtitles on, and check the lines, labels, order and delay.

**Acceptance Scenarios**:

1. **Given** call mode is off, **When** the user turns Subtitles on, **Then** the subtitle window appears and both tracks are listened to (req FR-30, FR-39)
2. **Given** Subtitles is on, **When** the other party says a 4 s phrase and pauses, **Then** its text appears labelled "Other party" within the time of SC-001 (req FR-54, FR-55, NFR-13)
3. **Given** Subtitles is on, **When** a person speaks for 25 s without a pause, **Then** the text arrives in phrases of at most 10 s each (req FR-54, decisions #177)
4. **Given** both sides speak at the same time, **When** both phrases are recognised, **Then** both are shown, ordered by when each phrase started, even if the later one was recognised first; while phrases of a track wait for their text, one waiting mark stands in the place of the oldest of them (req FR-56, decisions #456, #463)
5. **Given** the line count is 3, **When** a fourth phrase gets its text, **Then** the line filled longest ago leaves the window (req FR-56, decisions #463)
6. **Given** two people share one headset on the user's side, **When** both speak, **Then** both are labelled "Me" (req FR-55; accepted limit until 1c)
7. **Given** 2 min of silence and then 2 min of music without vocals, **When** Subtitles is on, **Then** no line appears (req FR-45)
8. **Given** the interface language is Russian, **When** lines appear, **Then** the labels are "Я" and "Собеседник" (req FR-15, FR-55)
9. **Given** the other party has just finished a phrase, **When** the system audio stops delivering data altogether, **Then** the phrase still appears within the time of SC-001 (req FR-54, decisions #244)

---

### User Story 2 - Keep working while the window is on top (Priority: P1)

The window stays visible over the call app, including a full-screen browser, and never takes the keyboard away. The user puts it where it doesn't cover anything important, and it opens there next time.

**Why this priority**: A window that steals typing during a call is worse than none.

**Independent Test**: Type into another app while lines arrive, then move and resize the window, restart and compare.

**Acceptance Scenarios**:

1. **Given** Google Meet in a full-screen browser and the cursor in its chat, **When** the window appears and lines arrive, **Then** the window is visible above Meet and typing is not interrupted (req FR-53)
2. **Given** the window is shown, **When** the user drags or resizes it, **Then** it moves or resizes, and the app the user was typing in still has the keyboard afterwards (req FR-53)
3. **Given** the window was moved and resized, **When** the app restarts and Subtitles is turned on, **Then** the window opens with the same position and size (req FR-53)
4. **Given** the window was last on a monitor that is now disconnected, **When** Subtitles is turned on, **Then** the window opens fully visible on an available monitor (req FR-53, failure branch)
5. **Given** the app has just started, **When** no toggle has been turned on, **Then** the subtitle window is not shown (req FR-30)
6. **Given** the window is shown, **When** the user clicks its "turn Subtitles off" control, **Then** the window closes, a running recording continues, and the app the user was typing in keeps the keyboard (req FR-31, FR-53, decisions #459)

---

### User Story 3 - Use Subtitles and Record independently (Priority: P1)

The user can have subtitles only, recording only, or both, and can change either during the call.

**Why this priority**: The two toggles are the owner's decision (#167), and a mistake here loses a recording.

**Independent Test**: Go through every toggle change on recorded tracks and check the window, the saved files and the absence of files.

**Acceptance Scenarios**:

1. **Given** a recording at minute 10, **When** Subtitles is turned on, **Then** the window appears and the saved tracks have no gap (req FR-31)
2. **Given** both are on, **When** Subtitles is turned off, **Then** the window closes and recording continues (req FR-31)
3. **Given** both are on, **When** Record is turned off, **Then** the call is saved, its final pass starts, subtitles continue, and an open warning that is not about storage moves to the subtitle window (req FR-31)
4. **Given** scenario 3, **When** Record is turned on again, **Then** a second call is saved separately, starting at that moment (req FR-31)
5. **Given** a 10-min session with only Subtitles on, **When** it ends, **Then** no new file with call audio or text exists on disk (req FR-51, decisions #164)
6. **Given** a recording during which Subtitles was turned on or off, **When** the call is saved, **Then** its record states whether Subtitles was on when the recording ended, having followed each change, and the log entry of the recording's start shows the state at that moment (decisions #254)
7. **Given** the tray menu, **When** the user opens "Call", **Then** Subtitles and Record are separate check items showing the current state, and "Stop" ends both (req FR-32)
8. **Given** a new install where no combination has been used, **When** the user presses the call hotkey, **Then** both Record and Subtitles start; the next press stops both (req FR-33, r4#7); **Given** settings saved by 1a, **Then** the first press starts Record only (decisions #457)
9. **Given** the last session used Subtitles only, **When** the hotkey is pressed, **Then** Subtitles only starts (req FR-33); **Given** the last session had both on and was ended by the indicator's Stop and then the subtitle window's control, **Then** both start (decisions #464); **Given** the hotkey asked for both and Record was refused, **When** the hotkey starts the next session, **Then** both are tried again (decisions #466)
10. **Given** a session is active, **When** call mode is activated again, **Then** the request applies to the current session and no second session starts (req FR-37)
11. **Given** only Subtitles has been on for 4 h, **When** the limit is reached, **Then** the window closes, listening stops and a notice says "maximum length reached" (decisions #454); **Given** both are on, **When** the recording reaches its 4 h, **Then** both end with that notice (decisions #458)
12. **Given** Subtitles is on, **When** the user dictates with the dictation hotkey, **Then** dictation works as without a call (req FR-36)

---

### User Story 4 - Know when subtitles are missing something (Priority: P1)

If the network or the engine fails, the user sees that a phrase is missing and why. The recording never suffers.

**Why this priority**: Silent loss makes the user trust text that is incomplete.

**Independent Test**: Use an engine that fails, times out or is slow, and check the marks and the recorded files.

**Acceptance Scenarios**:

1. **Given** Record and Subtitles are on, **When** the network is off for 30 s, **Then** the affected phrases are marked "…" with the reason, consecutive ones of a track in one mark with a count, the recording has no gap, and subtitles resume by themselves (req FR-58)
2. **Given** an engine that doesn't answer, **When** its time limit passes, **Then** the phrase is marked "…" with the reason and the next phrase is processed (req FR-58, FR-82)
3. **Given** an engine slower than the speech, **When** phrases pile up, **Then** at most 3 wait per track, the oldest waiting one is dropped, the window shows "… skipped", and the recording has no gap (req FR-54)
4. **Given** no usable subtitle engine is set up, **When** the user turns Subtitles on, **Then** the toggle is refused with "choose a subtitle engine" and the settings open (req FR-30)
5. **Given** scenario 4 with both toggles requested, **When** Subtitles is refused, **Then** Record still starts and only the notice is shown; the settings window doesn't open over the call (req FR-30, r3#5, r4#7)
6. **Given** one of the two tracks can't be opened, **When** the user turns Subtitles on, **Then** call mode doesn't start and a notice gives the reason (req FR-30)
7. **Given** Subtitles only, **When** one side is silent for more than 60 s while the other speaks, **Then** the matching warning of 1a appears in the subtitle window (req FR-46)
8. **Given** Subtitles only, **When** a track is lost or the microphone changes, **Then** the subtitle window says so until the user dismisses it, also with click-through on (req FR-39, FR-42)
9. **Given** the subtitle engine fails in any way, **When** a recording is running, **Then** the app keeps running and the recording is complete (req NFR-15)

---

### User Story 5 - Choose engines for calls and know where audio goes (Priority: P2)

The user picks one engine for subtitles and another for the final transcript, separately from dictation, and is told when the other party's voice is sent to a provider.

**Why this priority**: The default works without any setup; the choice adds control over cost, speed and privacy.

**Independent Test**: Give dictation, subtitles and the final different engines and check which one received each request.

**Acceptance Scenarios**:

1. **Given** the subtitle engine list, **When** the user opens it in 1b, **Then** the built-in engine is not offered (decisions #453)
2. **Given** the user never opened these settings, **When** Subtitles is turned on, **Then** the API engine of the dictation settings is used (req FR-66, r4#7)
3. **Given** the built-in engine for dictation, the local server for subtitles and the API engine for the final, **When** each is used, **Then** each uses its own engine and keys already saved are not asked for again (req FR-66)
4. **Given** the subtitle engine is in the cloud, chosen or the default, and its host was never announced, **When** the first session with it starts, Subtitles only included, **Then** the user is told once that the other party's audio goes to that host; the settings always show it (req FR-67)
5. **Given** an engine on this computer, **When** it is chosen, **Then** there is no such warning; **Given** an engine at `192.168.1.5`, **Then** there is one (req FR-67)
6. **Given** a subtitle engine that runs on this computer, **When** subtitles run, **Then** no audio or text leaves the computer (req NFR-16)

---

### User Story 6 - Adjust how subtitles look (Priority: P3)

The user sets the number of lines, font size and transparency, and can let clicks pass through the window.

**Why this priority**: The defaults are usable; this is comfort.

**Independent Test**: Change each setting while the window is open, then restart and compare.

**Acceptance Scenarios**:

1. **Given** the window is open, **When** the user changes the lines (2–4), font size or transparency and saves, **Then** the window changes without a restart, and the values persist (req FR-56, FR-57, FR-80)
2. **Given** new settings, **When** the window first opens, **Then** it has 3 lines, the default font size and 80 % opacity, with click-through off (req FR-57, FR-80)
3. **Given** click-through is on and no warning is shown, **When** the user clicks on the window, **Then** the click reaches the window under it (req FR-57)
4. **Given** click-through is on, **When** the user wants to move the window, **Then** click-through can be turned off without touching the window (req FR-57, failure branch)

---

### Edge Cases

- The app is closed or the PC shuts down with Subtitles only: nothing needs saving, so no question is asked; the 1a rules apply whenever Record is on (req FR-38).
- The PC sleeps: a recording ends as in 1a, and the subtitles end with it; Subtitles only ends too, and isn't restarted on wake (req FR-52).
- Record is turned off while Subtitles stays on: the 4 h of FR-023 count from that moment.
- An audio device changes during the session: the 1a rules for reopening a track apply; subtitles resume with the reopened track, and with only Subtitles on the notice appears in the subtitle window (req FR-41, FR-42).
- Subtitles is turned off while phrases wait: they are discarded, and a late answer neither reopens the window nor appears in a later session.
- An answer arrives after newer phrases are already shown: its text still becomes a line, placed by its start time (decisions #463).
- The speech detector can't be loaded: FR-008 says what happens.
- The user shares the whole screen: the window is visible to the others (accepted; the user docs say so).
- The engine returns empty text for a phrase: no line or mark stays for it; the waiting mark moves to the next waiting phrase of the track or goes away.
- Record ends by itself on low disk or a storage error, or by the indicator's Stop: Subtitles continue, and the 4 h of FR-023 count from that moment.
- A game or app in exclusive full screen may cover the window (accepted, requirements §10).
- Without headphones the other party may also be heard on the user's track and appear twice; echo handling is 1d.
- The log folder can't be written: subtitles work, and the existing rule for that case applies (req FR-84, FR-20).

## Requirements *(mandatory)*

### Functional Requirements

**Session and toggles**

- **FR-001**: Users MUST be able to turn Subtitles on and off independently of Record from the tray menu and through the last-used combination of the call hotkey; both are off at app start. The last-used combination is every toggle that was on at some time during the last session, however the session ended; a refusal is shown and does not change what was saved for that toggle, so the next press tries it again (decisions #464, #466). With only Subtitles on, the tray shows its usual icon with the tooltip "Subtitles are on" (decisions #469). Settings saved by 1a mean Record only, whether or not call mode was used; Record and Subtitles is the first combination only on a new install (req FR-30, FR-32, FR-33, decisions #457)
- **FR-002**: Changing one toggle MUST NOT interrupt the other or leave a gap in a recording (req FR-31)
- **FR-003**: Subtitles MUST be refused, with a reason, when no usable subtitle engine is set up. Usable means a valid address, a saved key and a model name for the API engine (a local server may have no model name, as in dictation, decisions #540), and a model that FR-009 allows; whether the server answers is not checked. That refusal MUST NOT cancel Record. The settings open only when Subtitles was requested alone; when Record starts or runs, only the notice is shown (req FR-30)
- **FR-004**: Call mode MUST NOT start when either track can't be opened, and MUST say why (req FR-30)
- **FR-005**: A saved call and the start entry in the log MUST state the real subtitles state, and the saved call MUST follow later changes of the toggle (decisions #254)
- **FR-006**: With only Subtitles on, the subtitle window MUST show both track levels and every 1a call warning that is not about storage: the 60 s silence warnings, a lost track, a changed microphone, a different communications device, and the provider notice. Each stays until dismissed; its dismiss control takes clicks even when click-through is on. With Record on, warnings stay in the recording indicator only. When Record is turned on or off while Subtitles stays on, warnings that are not dismissed and not about storage move to the window that now shows them (req FR-39, FR-42, FR-46, FR-67)

**From speech to lines**

- **FR-007**: The system MUST cut each track into phrases at speech pauses, and at 10 s when there is no pause. A phrase also ends when its track delivers no audio for the length of that pause, or is lost; audio from before and after such a break MUST NOT be joined into one phrase (req FR-54, decisions #177, #244)
- **FR-008**: Silence and music without vocals MUST produce no line. If the speech detector can't be loaded or fails, subtitles continue with the energy threshold, as in the 1a final pass, and the log records the fallback once per track; music may then produce lines (req FR-12, FR-45)
- **FR-009**: Each phrase MUST be recognised by the subtitle engine, using recognition only and never an engine mode that tells speakers apart; a model whose name contains "diarize" is refused for subtitles as not usable (FR-003). Each phrase is sent with the dictation speech-language setting, automatic or fixed, as for the final (req FR-54, FR-60, decisions #162, #460)
- **FR-010**: At most 3 phrases per track MUST wait; when a fourth arrives, the oldest waiting one is dropped and "… skipped" is shown (req FR-54)
- **FR-011**: A phrase that fails or exceeds its engine's existing time limit MUST be shown as "…" with the reason, and later phrases MUST continue. Consecutive failed or skipped phrases of one track share one mark with a count, which takes one line. Consecutive means that no phrase of that track was recognised in between; lines of the other track don't matter. The mark takes the place and the reason of its newest phrase ("skipped" is a reason), and each new failure counts as filling it again (req FR-58, FR-82, decisions #456)
- **FR-012**: No failure or slowness of subtitles may stop the app or damage a recording (req FR-54, FR-58, NFR-15). One accepted exception: a crash inside the speech detector's native code can close the app. The recording up to about the last 10 s is then recovered at the next start, as in 1a (decisions #468)

**Window**

- **FR-013**: The window MUST show the last 2–4 lines (default 3), each labelled by track. The limit counts lines with text or a failure mark. Phrases waiting for an answer don't count: each track shows at most one waiting mark, placed by the start time of its oldest waiting phrase. When its text or failure arrives, a phrase becomes a line; the window keeps the lines filled last, up to the limit (decisions #456, #463). Lines are ordered by the start time of the phrase on one clock common to both tracks. A line is one phrase and may wrap over several rows; when the lines don't fit, the oldest text is hidden first and the newest phrase stays fully visible, down to a minimum window size; a newest phrase that does not fit by itself loses its first rows and its end stays visible (decisions #542). Lines stay until newly filled ones replace them (req FR-55, FR-56)
- **FR-014**: The window MUST stay above other windows and MUST NOT take keyboard focus when it appears, updates, is moved or is resized (req FR-53)
- **FR-015**: The window MUST be movable and resizable, and MUST restore its position and size, corrected to a visible place when the monitor is gone (req FR-53)
- **FR-028**: The window MUST have one permanent control, which turns Subtitles off; with click-through on, the tray menu does this. A warning adds its dismiss control (FR-006). Neither control takes keyboard focus. It has no Record control (decisions #459, which replaces the toggle buttons of ADR-007)
- **FR-029**: The window MUST NOT show a phrase's language; a language returned by the engine is discarded with the phrase (req FR-59, decisions #461)
- **FR-016**: Users SHOULD be able to set font size, transparency and click-through, and to turn click-through off from outside the window (req FR-57)
- **FR-017**: All new texts MUST exist in English and Russian (req FR-15)

**Engines and settings**

- **FR-018**: Users SHOULD be able to choose, for subtitles and for the final separately, one of the two engines already set up for dictation: the API engine or the local server, each with its own address, model and key. A call engine has no address, model or key of its own in 1b. Both default to the API engine (req FR-66, FR-80, decisions #455)
- **FR-019**: In 1b the subtitle engine MUST be an API engine, in the cloud or on a local server; the built-in engine MUST NOT be offered for subtitles until 1d (req FR-54, NFR-15, decisions #453)
- **FR-020**: The "Calls" settings tab MUST contain the engine choices and the window settings; changes apply without a restart and persist. A change of the subtitle engine, its address, model or key applies to every phrase not yet sent, waiting ones included; a request already sent is finished. If the engine is no longer usable, Subtitles stays on and phrases are marked "…" with the reason (req FR-80)
- **FR-021**: The system MUST warn that the other party's audio goes to a named host: always in settings, and once per cloud host, the first time call mode uses that host for subtitles or the final, whether the engine was chosen or is the default. Hosts already announced in 1a are not announced again. If the engine changes during a session, the notice MUST appear before the first phrase or the first part of a recording goes to the new host. When a final pass runs with no call window open, the notice is a Windows notification that names the host (req FR-67, decisions #465, #470)

**Privacy and limits**

- **FR-022**: Subtitles MUST NOT write call audio, text or the detected language of phrases to disk; they exist in memory only while needed (req FR-51, FR-59)
- **FR-023**: A session with only Subtitles on MUST end by itself 4 h after Subtitles-only listening began, with the notice "maximum length reached"; while Record is on, the recording's own 4 h limit applies and ends Subtitles too (req FR-50, decisions #454, #458)
- **FR-024**: The microphone and system audio MUST be released as soon as neither toggle needs them (req NFR-02)
- **FR-025**: The log MUST hold: the start and stop of each toggle with the cause; a refused Subtitles start with its reason; per phrase its track and either the time from the end of speech to the line being shown, or the failure reason, or "skipped", "empty" (the engine returned no text) or "discarded" (Subtitles was turned off before the answer); and device changes with only Subtitles on. It MUST NOT hold text, audio, keys or device names (req FR-84, NFR-04)

**Final transcript**

- **FR-026**: Subtitle text MUST NOT enter the final transcript, which is always made from the recorded tracks (req FR-60)
- **FR-030**: While Subtitles is on and uses the same local server as the final, a final pass MUST send no new part of a recording; it resumes by itself when Subtitles goes off, and no part is lost. A pass on another engine doesn't wait (decisions #467)
- **FR-027**: The final's word error rate MUST be compared with that of the subtitles on the same test recordings, without the product storing subtitle text (req FR-60, FR-51)

### Key Entities

- **Phrase**: a piece of speech from one track with a start and an end, at most 10 s long; waiting, being recognised, shown, failed or skipped. Exists in memory only.
- **Subtitle line**: what the window shows for a phrase: the label and the text, a waiting mark, or a failure mark with a reason and a count.
- **Call session**: the 1a session, now with Record, Subtitles or both active.
- **Subtitle settings**: number of lines, font size, transparency, click-through, window position and size.
- **Call engine choice**: the engine for subtitles and the engine for the final, separate from dictation.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: In at least 90 % of all phrases of a session, not counting empty and discarded ones, and with failed and skipped ones counted as late, the text is shown within 4 s after the last moment of speech in the phrase, over at least 100 phrases of a real call, with the cloud engine named in NFR-13 on a connection of at least 20 Mbit/s (req NFR-13; its 6 s figure for the built-in engine is checked in 1d, decisions #453)
- **SC-002**: On one real call the owner reads subtitles of both sides from start to end within SC-001 (requirements §3, 1b "done when")
- **SC-003**: With the network off for 30 s, the recording has 0 s of gaps, every lost phrase is marked, and the first phrase spoken after both the network is back and the engine's time limit has passed is shown without user action (req FR-58)
- **SC-004**: 0 lines appear during 2 min of silence and 2 min of music without vocals, with the speech detector working (req FR-45)
- **SC-005**: After a 10-min Subtitles-only session there are 0 new files with call audio or text, and 0 words of the call in the log (req FR-51, NFR-04)
- **SC-006**: While the user types in another app during 20 consecutive lines, 0 keystrokes are lost (req FR-53)
- **SC-007**: On the test recordings the final's word error rate is no higher than that of the subtitles (req FR-60)

**Where each is checked** (requirements §9): phrase cutting, queue, session changes and "nothing on disk" by automated tests with recorded tracks; the window's contents and settings by interface tests; window behaviour, real speech detection and the install check by the Windows build; SC-001, SC-002, SC-006 over a full-screen call and SC-007 on the owner's PC.

## Assumptions

- The pause that ends a phrase is about 600 ms (decisions #177). It is a tuning value, not a user setting.
- A user who already used Record in 1a keeps "Record only" as the last combination; so does a 1a user who never used it, because 1a's settings can't tell them apart (decisions #457).
- The recording indicator stays about recording. With Subtitles only, the subtitle window shows the levels and warnings.
- Click-through is turned off from the tray menu or the settings. The requirements don't say where.
- In 1b the final can use the API engine or the local server; the built-in engine for the final comes in 1d (decisions #455).
- The comparison in FR-027 runs on test recordings through a measurement tool, not through a user feature.
- No command-line way to start Subtitles is added; 1a's switch covers Record only.
- The consent guidance written for 1a also covers subtitles, because they too send the other party's voice to a provider (decisions #165).
- 1a's subtitle feed carries no times and doesn't fill playback pauses when nothing is recorded; the plan extends it for FR-007, FR-013 and FR-025. How often real call apps stop the system audio stream is not verified.
- FR-025 replaces the 1a rule that subtitles write no log line, and FR-006 the 1a rule that device warnings are not shown with only Subtitles on; the 1a tests of those rules change with them. Nothing is still written about the content of the call.
- With both toggles on, speech is sent twice: phrase by phrase for the subtitles, and as whole tracks for the final. The user docs say so.
- **Risk**: the delivered 1a indicator is a Tauri window that can be dragged without taking focus, tested in Windows CI; the check on a real PC is T-159, which comes later and blocks nothing (decisions #471). (Decisions #301 chose a native window for it; no later decision records why the Tauri window stayed.) Resizing without taking focus is unproven. Planning starts with a trial of resizing and of the dismiss control with click-through on. If the dismiss control can't take clicks alone, click-through pauses while a warning is shown. If resizing fails, the size is set in the "Calls" settings, the window is only dragged, and US2 scenario 2, FR-014 and FR-015 apply to dragging alone (decisions #462).
