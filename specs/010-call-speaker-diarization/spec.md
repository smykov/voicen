# Feature Specification: Call Mode 1c — Who Said What

**Feature Branch**: `010-call-speaker-diarization` (spec directory; work happens on `main` per project rules)

**Created**: 2026-12-23

**Status**: The findings of roast round 1 (`reviews/1.md`) are worked in and its five questions answered by the owner; not reviewed again since. The trials run before `/speckit-plan`

**Input**: `/speckit-specify` was started without a description; the subject is the next agreed stage without a spec: "Call mode, stage 1c 'Diarization': the transcript of a recorded call tells the people on the other side apart: 'Other party 1', 'Other party 2', and so on."

**Source requirements**: `docs/requirements.md` v7: FR-62, FR-74 and success criterion 2 (section 3, row 1c); touched: FR-60, FR-63, FR-64, FR-65, FR-66, FR-67, FR-71, FR-73, FR-80, FR-81, FR-82, FR-83, FR-84, NFR-04, NFR-09, NFR-13, NFR-15, NFR-16, NFR-21 and the call data of section 7. Decisions #161, #162, #173, #178, #182, #204, #205, #465, #476–#483.

**Prerequisites**: spec 007 (1a, recording and transcript). User Stories 1–4 need nothing else; User Story 5 needs the engine choice for calls of spec 008. If 008 and 010 are built at the same time, changes to the final pass are made one after the other.

**Trials before planning**, each a task of this spec (#205):

1. Test recordings: licences, a search for a Russian recording with several speakers, the named sets for SC-001 and SC-003.
2. Cloud service: limits, formats and price.
3. Local models: licences, size and accuracy; peak memory and time on a 1-hour and a 4-hour track; whether a run can be stopped within 5 seconds and limited to a number of people; which supported recognition engines return word times.

If no freely distributable local model reaches SC-001, or a run cannot be stopped, or the installed size exceeds NFR-09, planning stops and the owner decides. The third trial confirms or reopens running separation inside the app (#182).

**Not in 1c**: speakers in live subtitles (they stay labelled by track), telling apart two people at one microphone (a later item, #204), recognising the same person in different calls by voice, the built-in recognition engine for calls and the user's own server for separation (1d or later).

## Clarifications

### Session 2026-12-23

- Q: How do the local speaker models arrive (FR-010)? → A: the app offers the download once, when speakers are first to be separated, with its size; after a "no" the other side stays one "Other party".
- Q: What is shown when the text is recognised but separation fails (FR-015)? → A: the text with one "Other party", the reason and a repeat of the separation. FR-62 and FR-65 of the requirements change accordingly.
- Q: How is a wrong number of people corrected (FR-025)? → A: by merging, and by stating how many people were on the other side; then the speakers are separated again without a new recognition.

### Session 2026-12-23, after roast round 1

- Q: When does the user get the text (FR-030)? → A: at once, with one "Other party"; the names appear when separation ends, without a second notification; the text of waiting calls goes first.
- Q: How do calls without speakers get them (FR-031)? → A: a "Separate speakers" button on each such call, without a new recognition.
- Q: Does cloud separation stay in 1c (FR-012)? → A: only if the trial shows that a 60-minute track fits one request; otherwise it moves out of 1c.
- Q: May separation run while the next call is recorded (FR-019)? → A: no, it waits until call mode is off.
- Q: Are the other parties renumbered after a merge (FR-003)? → A: no, the numbers stay.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - The transcript shows who spoke (Priority: P1)

After a call with several people on the other side, the user opens the transcript and sees "Me", "Other party 1", "Other party 2" at the lines.

**Why this priority**: it is the reason for the stage. Without it, decisions and promises in a group call cannot be tied to a person.

**Independent Test**: record a call whose system sound is a test recording with three known speakers; the finished transcript has three other parties, and the lines match the known labelling within SC-001.

**Acceptance Scenarios**:

1. **Given** a recorded call with two people on the other side, **When** separation has ended, **Then** their lines carry two different names, numbered in the order in which they first speak.
2. **Given** the same call, **Then** every line of the user's microphone is "Me", whatever voices it holds.
3. **Given** a one-to-one call, **Then** the transcript has "Me" and one "Other party", without a number.
4. **Given** a person speaks at the start and again 40 minutes later, **Then** both lines carry the same name.
5. **Given** nobody spoke on the other side, **Then** the transcript has only "Me" lines and the call is ready, not failed.
6. **Given** the text is recognised and separation waits or runs, **Then** the transcript is readable with one "Other party" and the note "Separating speakers"; when separation ends, the open transcript shows the names without a second notification.
7. **Given** a ready call that was never separated, also one from before 1c, **When** the user presses "Separate speakers", **Then** the names appear and the text is not recognised again.

---

### User Story 2 - Speakers are separated on my computer (Priority: P1)

The user separates speakers without the separation itself sending anything out, and knows what is downloaded for it. The text of the call may still be recognised by a cloud host, as in 1a.

**Why this priority**: a call holds other people's voices, so local work is the default (#162).

**Independent Test**: with the network cut after the models are present, separate the speakers of a recorded call whose text is already recognised.

**Acceptance Scenarios**:

1. **Given** the models are not on the computer, **When** speakers are to be separated for the first time, **Then** the app offers the download once, with its size, and starts it only after a yes. The transcript is readable meanwhile with one "Other party".
2. **Given** the user said no, **Then** the offer does not come back by itself, the other side stays one "Other party", and the download can be started later from the settings.
3. **Given** the download is cut off, **Then** no damaged file is used, the user sees the reason and can repeat it, and recording and recognition work as before.
4. **Given** the models are present, **When** speakers are separated, **Then** neither sound nor voice data leaves the computer for it.
5. **Given** separation is running, **When** the user dictates or records a new call, **Then** neither is lost or refused because of it; when call mode is turned on, separation stops and starts again after call mode is off.

---

### User Story 3 - A failure does not cost me the call (Priority: P1)

Separation fails or takes too long, and the user still has the recording and can try again.

**Why this priority**: separation is an addition to the text; its fault must not take away what 1a already gives.

**Independent Test**: make the separation step fail on a call with recognised text; check what the user can open, then repeat with the step working.

**Acceptance Scenarios**:

1. **Given** the text is recognised and separation fails, **Then** the recording is kept, the user sees the reason, and the recognised text is readable with one "Other party", next to the reason and a repeat button; the call is not "failed".
2. **Given** a failed separation, **When** the user repeats it with success, **Then** the names appear, the reason is gone, and the text was not recognised again.
3. **Given** separation exceeds its time limit, **Then** it is stopped and treated as a failure with that reason.
4. **Given** the user exits the app during separation, **Then** separation starts again by itself at the next start.
5. **Given** the app crashed or the PC lost power during separation, **Then** after the next start the call is ready with one "Other party" and the reason "interrupted", is not separated again until the user asks, and its text is not recognised again.

---

### User Story 4 - I correct the result (Priority: P2)

One person was split into two names, or a name should be a real one. The user merges and renames.

**Why this priority**: no method is without mistakes; merging is the cheapest correction (FR-74, Should).

**Independent Test**: in a transcript with three other parties merge two of them; the transcript, a copy and an export all show two.

**Acceptance Scenarios**:

1. **Given** "Other party 1" and "Other party 3" are one person, **When** the user merges the second into the first and confirms, **Then** all their lines carry the first one's name and colour, in the window, in copies and in later exports.
2. **Given** a merge, **When** the app is restarted, **Then** the result is the same.
3. **Given** the disk refuses the write, **Then** the transcript stays as it was before the merge and the user sees the reason.
4. **Given** the user renamed "Other party 2" to "Anna", **When** the user has the call transcribed again with separation, **Then** the app says beforehand that the names of the other parties will be reset; "Me" keeps its name.
5. **Given** a wrong number of people was found, **Then** the user can state how many people were on the other side; after a notice that the names and merges of the other parties will be reset, the speakers are separated again into at most that many, and the text stays the same.

---

### User Story 5 - A cloud service separates the speakers (Priority: P3)

The user chooses a cloud engine that recognises and separates in one step for calls.

**Why this priority**: it is optional, and it depends on the trial of its limits and price (#205).

**Independent Test**: choose the cloud engine, process a short call and one above the service's limit against a stand-in service.

**Acceptance Scenarios**:

1. **Given** the cloud engine is chosen and its host was not announced yet, **Then** the notice of FR-67 is shown once for this host before any sound is sent.
2. **Given** the other party's track fits one request, **Then** the names come from the service.
3. **Given** the track does not fit one request, **Then** its speakers are separated locally, and the user can see which method was used.
4. **Given** this engine is chosen for calls, **Then** dictation and live subtitles keep their own engines.

### Edge Cases

- Two people on the other side speak at once: the line goes to the one who speaks longer in it; no line is dropped.
- One recognised line holds two voices in turn: it is split where the time of the words is known; otherwise it goes to the longer speaker.
- Very short replies ("yes", "aha"): they may go to the wrong person, but must not create a new person on their own.
- Music, a ringtone or a system sound without speech: it makes no other party.
- One person changes from a headset to a phone in the middle of the call: a second name may appear; merging corrects it.
- A system track that is unreadable: separation fails with that reason. A system track without speech: separation is skipped without an error. A call whose track file is missing stays "damaged", as in 1a.
- A line in which no voice was found: it goes to the person speaking nearest in time.
- The call is deleted while its speakers are being separated: separation stops within the time of FR-016 and nothing of the call remains.
- All other parties are merged into one: the last remaining one is shown without a number, unless it was renamed.
- Two parties carry the same name given by the user: they stay two people until they are merged.
- The user states more people than the voices show: fewer names may appear, and no empty one is shown.
- A call recorded before 1c: it stays readable as it is; speakers appear only if the user asks for them (FR-031).

## Requirements *(mandatory)*

### Functional Requirements

**Separation**

- **FR-001**: The app MUST tell apart the people on the system track of a recorded call and give every line of that track to one of them. If nobody is found but the track has lines, they belong to one "Other party", and this is a success. (FR-62)
- **FR-002**: Every line of the microphone track MUST be "Me"; the microphone track is never analysed for speakers. (FR-62, #204)
- **FR-003**: Other parties MUST be numbered 1…N in the order of their first line; a single one is shown without a number. Numbers are given once per separation and do not change after a merge; when a merge leaves one other party, its number is dropped unless the user named it. The app MUST store whether a name was given by the user.
- **FR-004**: One person MUST keep one name for the whole call, whatever the length of the call or the pieces in which it is processed.
- **FR-005**: The final pass MUST ask for word times as well as segment times where the engine gives them; a refusal of word times falls back to segment times. A line with two voices MUST be split where the time of the words is known, and otherwise go to the voice that speaks longer in it. With an engine that gives no times a line is at most one speech phrase and is not split; the call view says that speakers are less exact with this engine. No recognised text may be lost or repeated because of separation.
- **FR-006**: Separation MUST run only on finished recordings. Live subtitles keep their labels by track, and a subtitles-only call stores nothing.
- **FR-007**: Calls recorded before 1c MUST stay readable without conversion and get speakers when the user asks for them (FR-031). Every new stored field is optional, and its absence means "not separated"; a test opens stored 1a files unchanged. Going back to a version before 1c is not supported for calls separated in 1c, and the release notes say so.

**Where it runs**

- **FR-008**: Separation MUST run on the user's computer by default and send nothing out. (NFR-16)
- **FR-009**: The local models MUST be downloaded, not shipped in the installer, checked for integrity before use, and shown in the settings with their size and a way to delete them. They are downloaded, checked and deleted as one item. Too little disk space is refused before the download starts, naming the space needed; a request while another model is downloading is refused with that reason; deleting is refused while separation runs. The uninstaller treats them as it treats recognition models (FR-28).
- **FR-010**: The app MUST offer the download of the models once, when speakers are first to be separated, naming its size, and MUST NOT download before a yes. After a no it MUST NOT ask again by itself; the download stays available in the settings. The offer opens the settings page of the models, where the download is confirmed. It is shown in the Calls window; closing it without an answer is not a "no", and it stays on the call until answered. Neither the offer nor the settings may suggest that the call stays on the computer when its text is recognised by a cloud host.
- **FR-011**: The user MUST be able to turn separation off; the other side is then one "Other party", as in 1a.
- **FR-012**: If the trial shows that a 60-minute track fits one request, a cloud engine that recognises and separates MUST be offered for calls only, used for a system track that fits one request. Otherwise User Story 5 leaves 1c. The microphone track and a system track that does not fit are recognised by the call's ordinary final engine, and such a system track is separated locally. If the service fails, the call fails as in FR-65. A repeat with a stated number is always local. (#162, #481)
- **FR-013**: Before the other party's sound first goes to a cloud host for calls, the notice of FR-67 MUST be shown, once per host; a host already announced is not announced again. If spec 009 replaces the notice by a consent, that consent applies here too. (FR-67, #465)
- **FR-014**: The engines used for text and for speakers MUST be saved with the call and be visible in it.

**Failures**

- **FR-015**: When the text is recognised and separation fails, the call MUST be ready, not "failed": its text is shown with one "Other party", the reason, and a repeat of the separation alone. The recording MUST be kept. (FR-62, FR-65)
- **FR-016**: Local separation MUST stop after 30 minutes per hour of recording, but not before 2 minutes, and count as failed; waiting in the queue and downloading do not count. Stopping, by the limit or by a deletion, takes at most 5 seconds (proposal). (amends FR-82)
- **FR-017**: A crash or stop inside separation MUST NOT damage the recording, the previous transcript or other calls. Separation interrupted by a normal exit starts again at the next start; after an unexpected end of the app it is not started again until the user asks, so one recording cannot crash the app at every start. The recognised text is never recognised again because of this. (NFR-15, amends FR-83)
- **FR-018**: While a call is processed again, its previous transcript MUST stay in place until the new one is complete. This changes 1a, where "Transcribe again" removes the transcript first. If the new recognition fails, the call shows the failure and its previous transcript, names and merges stay readable. If recognition succeeds and separation fails, the new text replaces the old one with one "Other party" (FR-015).
- **FR-019**: Separation MUST NOT delay dictation, live subtitles or the start of a new recording. It MUST NOT run while call mode is on: it waits, and a running one is stopped within the time of FR-016 and started again after call mode is off; the time limit then starts anew. (#482)

**Order of work**

- **FR-030**: The recognised text MUST be saved and readable, and "Transcript ready" sent, before separation starts. While separation waits or runs, the call is ready, its other side is one "Other party", and the call view says "Separating speakers". When it ends, the open view updates without a second notification. Recognition of any waiting call goes before separation of any other. (#479)
- **FR-031**: "Separate speakers" MUST be available on every ready call that has its recording and has not been separated, calls from before 1c included, without a new recognition. If the models are absent, it opens the offer of FR-010. After a yes, the call that caused the offer and the calls finished during the download are separated by themselves; other calls only on request. (#480)

**Corrections**

- **FR-020**: The user MUST be able to merge one other party into another after a confirmation that names both and says that a merge can be undone only by separating again; "Me" cannot be merged. (FR-74)
- **FR-021**: A merge MUST change all lines at once or none, survive a restart, and apply to copies and later exports.
- **FR-022**: Merging MUST be refused with a reason while the call is being recorded or processed.
- **FR-023**: Renaming MUST work for each other party as in 1a. (FR-73)
- **FR-024**: Processing with separation MUST reset the names of the other parties, keep the name of "Me", and say so before it starts. Merges are reset in the same way. Names and merges are replaced in the same step as the lines, only when the new result is complete. While separation waits or runs, renaming and merging other parties is refused with the reason; renaming "Me" and the call stays possible. If the new result has one other party because separation is off or failed, the names of the others are removed, and the notice says so.
- **FR-025**: The user MUST be able to state the number of people on the other side and have the speakers separated again without a new recognition; the result has at most that many. The number is a whole number from 1 to 10 (proposal), and anything else is refused at the field; 1 gives one "Other party" without running the models. It is saved with the call and used for its later separations until changed. Every repeat starts from the lines as recognised, not from lines split earlier. The names and merges are reset as in FR-024. A failed repeat MUST leave the transcript as it was.
- **FR-026**: Each other party MUST differ by its name as well as by colour, and all actions MUST work from the keyboard. Colours repeat after the last one.

**Privacy**

- **FR-027**: Logs MUST NOT hold text, sound, names given by the user, or voice data. They MUST record, for each separation, its start and end, method and model version, length of the track, time taken, number of people found, and the outcome with its reason (missing model, damaged model, time-out, storage, interrupted, other), and the download and deletion of the models. (NFR-04, FR-20, FR-84)
- **FR-028**: Data that describes a voice MUST be dropped when separation ends; it is neither saved nor compared between calls.
- **FR-029**: The licence and source of every model and library added MUST be listed with the app's third-party notices, and only those that allow free distribution may be used. (NFR-21)

### Key Entities

- **Speaker**: a person within one call: "Me" or an other party with a number, a shown name and a colour. It has no link to speakers of other calls.
- **Line**: a piece of recognised text with its start, end and one speaker.
- **Separation result**: which method was used, whether it succeeded, and the reason if not.
- **Speaker models**: downloaded files with a size, licence, version and state (absent, downloading, ready, damaged).

## Success Criteria *(mandatory)*

- **SC-001**: On open recordings of real conversations with 2–3 people on the other side, speech given to a wrong person, missed or invented is at most 20 % of speech time. It is measured on the output of the separation, overlapping speech included, with a tolerance at the boundaries fixed before tuning, on a named, checksummed set kept apart from the recordings used for tuning. The error of the finished lines on the same set is reported next to it, without a limit. (success criterion 2, CA-1)
- **SC-002**: On the test set of SC-001 and two real 10-minute calls made with headphones and labelled by hand by the owner, "Me" or "other party" is right for at least 95 % of speech time. At least one of the two calls has two or more people on the other side, named in the labels; the error in telling them apart is reported, not limited. (success criterion 2)
- **SC-003**: Of 10 one-to-one test calls of at least 10 minutes, at least 9 show exactly one other party. The first trial names the calls and their source.
- **SC-004**: Speakers of a one-hour call are separated on the owner's PC within 15 minutes (proposal, to be fixed after the trial, below the limit of FR-016), and a dictation made meanwhile gives its text without an error.
- **SC-005**: In every tested failure (a missing or damaged model, a time-out, a full disk, a stopped app) the recording is intact and a repeat succeeds.
- **SC-006**: With local separation and the network watched, no byte of the call leaves the computer for it.
- **SC-007**: The installed app without the downloaded models stays within 100 MB. (NFR-09)
- **SC-008**: The user merges two wrongly split people in at most 15 seconds from the open transcript.

**Where each is checked**: SC-005, SC-006 and SC-007 by automatic tests; SC-001 and SC-003 by a measurement on open recordings outside the ordinary checks; SC-004 on the owner's PC; SC-002 and SC-008 by the owner.

## Assumptions

- Most of the owner's calls are one-to-one, so a needless split is the worse mistake; the tuning favours fewer people when in doubt.
- Accuracy is tuned on open recordings of real conversations, not on synthetic speech (#173). If no Russian recording with several speakers is found, Russian is judged on the owner's two labelled calls only.
- "Not in 1c" follows earlier decisions and is not asked again.
- The values of SC-003, SC-004 and SC-008, the stopping time of FR-016 and the range of FR-025 are proposals, to be adjusted after the trials.
- New libraries need the owner's approval when 1c starts (#178); the trials supply their licences and size.
- Translations saved with a call (spec 009) belong to lines: a merge keeps them, a new recognition makes them anew. Translation starts after separation has ended or failed. A repeat of separation keeps the translation of every line whose text and limits did not change, and translates only the others.
- In the same change as 1c, `docs/requirements.md` is amended in section 7 (fields for the state, reason and stated number), FR-82 and FR-83 (the crash rule of FR-017), next to FR-62, FR-65, FR-81 and the call-mode rule of FR-83, which are already amended.
