# Feature Specification: Call Mode 1c — Who Said What

**Feature Branch**: `010-call-speaker-diarization` (spec directory; work happens on `main` per project rules)

**Created**: 2026-12-23

**Status**: Ready for a roast or for planning; the three questions are answered by the owner (Clarifications)

**Input**: `/speckit-specify` was started without a description; the subject is the next agreed stage without a spec: "Call mode, stage 1c 'Diarization': the transcript of a recorded call tells the people on the other side apart: 'Other party 1', 'Other party 2', and so on."

**Source requirements**: `docs/requirements.md` v7: FR-62, FR-74 and success criterion 2 (section 3, row 1c); touched: FR-60, FR-63, FR-65, FR-66, FR-67, FR-73, FR-82, NFR-04, NFR-09, NFR-13, NFR-15, NFR-16, NFR-21 and the call data of section 7. Decisions #161, #162, #173, #178, #182, #204, #205.

**Prerequisites**: spec 007 (1a, recording and transcript). Specs 008 and 009 are not needed. Three trials come first, each a task of this spec (#205): the licences of the test recordings and a search for a Russian recording with several speakers; the limits and price of the cloud service that separates speakers; the licences, size and accuracy of the local models.

**Not in 1c**: speakers in live subtitles (they stay labelled by track), telling apart two people at one microphone (a later item, #204), recognising the same person in different calls by voice, the built-in recognition engine for calls and the user's own server for separation (1d or later).

## Clarifications

### Session 2026-12-23

- Q: How do the local speaker models arrive (FR-010)? → A: the app offers the download once, when speakers are first to be separated, with its size; after a "no" the other side stays one "Other party".
- Q: What is shown when the text is recognised but separation fails (FR-015)? → A: the text with one "Other party", the reason and a repeat of the separation. FR-62 and FR-65 of the requirements change accordingly.
- Q: How is a wrong number of people corrected (FR-025)? → A: by merging, and by stating how many people were on the other side; then the speakers are separated again without a new recognition.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - The transcript shows who spoke (Priority: P1)

After a call with several people on the other side, the user opens the transcript and sees "Me", "Other party 1", "Other party 2" at the lines.

**Why this priority**: it is the reason for the stage. Without it, decisions and promises in a group call cannot be tied to a person.

**Independent Test**: record a call whose system sound is a test recording with three known speakers; the finished transcript has three other parties, and the lines match the known labelling within SC-001.

**Acceptance Scenarios**:

1. **Given** a recorded call with two people on the other side, **When** the transcript is ready, **Then** their lines carry two different names, numbered in the order in which they first speak.
2. **Given** the same call, **Then** every line of the user's microphone is "Me", whatever voices it holds.
3. **Given** a one-to-one call, **Then** the transcript has "Me" and one "Other party", without a number.
4. **Given** a person speaks at the start and again 40 minutes later, **Then** both lines carry the same name.
5. **Given** nobody spoke on the other side, **Then** the transcript has only "Me" lines and the call is ready, not failed.

---

### User Story 2 - Speakers are separated on my computer (Priority: P1)

The user separates speakers without sending the call anywhere, and knows what is downloaded for it.

**Why this priority**: a call holds other people's voices, so local work is the default (#162).

**Independent Test**: with the network cut after the models are present, separate the speakers of a recorded call whose text is already recognised.

**Acceptance Scenarios**:

1. **Given** the models are not on the computer, **When** speakers are to be separated for the first time, **Then** the app offers the download once, with its size, and starts it only after a yes. The transcript is readable meanwhile with one "Other party".
2. **Given** the user said no, **Then** the offer does not come back by itself, the other side stays one "Other party", and the download can be started later from the settings.
3. **Given** the download is cut off, **Then** no damaged file is used, the user sees the reason and can repeat it, and recording and recognition work as before.
4. **Given** the models are present, **When** speakers are separated, **Then** neither sound nor voice data leaves the computer for it.
5. **Given** separation is running, **When** the user dictates or records a new call, **Then** neither is lost or refused because of it.

---

### User Story 3 - A failure does not cost me the call (Priority: P1)

Separation fails or takes too long, and the user still has the recording and can try again.

**Why this priority**: separation is an addition to the text; its fault must not take away what 1a already gives.

**Independent Test**: make the separation step fail on a call with recognised text; check what the user can open, then repeat with the step working.

**Acceptance Scenarios**:

1. **Given** the text is recognised and separation fails, **Then** the recording is kept, the user sees the reason, and the recognised text is readable with one "Other party", next to the reason and a repeat button; the call is not "failed".
2. **Given** a failed separation, **When** the user repeats it with success, **Then** the names appear, the reason is gone, and the text was not recognised again.
3. **Given** separation exceeds its time limit, **Then** it is stopped and treated as a failure with that reason.
4. **Given** the app is closed or the PC loses power during separation, **Then** after the next start the call is neither stuck nor lost, and can be processed again.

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

1. **Given** the cloud engine is chosen and its host has no consent yet, **Then** the app asks once for this host, and sends nothing before a yes.
2. **Given** the other party's track fits one request, **Then** the names come from the service.
3. **Given** the track does not fit one request, **Then** its speakers are separated locally, and the user can see which method was used.
4. **Given** this engine is chosen for calls, **Then** dictation and live subtitles keep their own engines.

### Edge Cases

- Two people on the other side speak at once: the line goes to the one who speaks longer in it; no line is dropped.
- One recognised line holds two voices in turn: it is split where the time of the words is known; otherwise it goes to the longer speaker.
- Very short replies ("yes", "aha"): they may go to the wrong person, but must not create a new person on their own.
- Music, a ringtone or a system sound without speech: it makes no other party.
- One person changes from a headset to a phone in the middle of the call: a second name may appear; merging corrects it.
- A call without a system track, or with an empty one: separation is skipped without an error.
- The call is deleted while its speakers are being separated: processing stops and nothing of the call remains.
- All other parties are merged into one: the last remaining one is shown without a number, unless it was renamed.
- Two parties carry the same name given by the user: they stay two people until they are merged.
- The user states more people than the voices show: fewer names may appear, and no empty one is shown.
- A call recorded before 1c: it stays readable as it is; speakers appear only if the user asks to process it again.
- The recording was removed and only the text is left: separation is not offered, with the reason.

## Requirements *(mandatory)*

### Functional Requirements

**Separation**

- **FR-001**: The app MUST tell apart the people on the system track of a recorded call and give every line of that track to one of them. (FR-62)
- **FR-002**: Every line of the microphone track MUST be "Me"; the microphone track is never analysed for speakers. (FR-62, #204)
- **FR-003**: Other parties MUST be numbered 1…N in the order of their first line; a single one is shown without a number.
- **FR-004**: One person MUST keep one name for the whole call, whatever the length of the call or the pieces in which it is processed.
- **FR-005**: A line with two voices MUST be split where the time of the words is known, and otherwise go to the voice that speaks longer in it. No recognised text may be lost or repeated because of separation.
- **FR-006**: Separation MUST run only on finished recordings. Live subtitles keep their labels by track, and a subtitles-only call stores nothing.
- **FR-007**: Calls recorded before 1c MUST stay readable without conversion and get speakers when the user has them processed again.

**Where it runs**

- **FR-008**: Separation MUST run on the user's computer by default and send nothing out. (NFR-16)
- **FR-009**: The local models MUST be downloaded, not shipped in the installer, checked for integrity before use, and shown in the settings with their size and a way to delete them.
- **FR-010**: The app MUST offer the download of the models once, when speakers are first to be separated, naming its size, and MUST NOT download before a yes. After a no it MUST NOT ask again by itself; the download stays available in the settings.
- **FR-011**: The user MUST be able to turn separation off; the other side is then one "Other party", as in 1a.
- **FR-012**: If the trial confirms its limits, a cloud engine that recognises and separates MUST be offered for calls only, used for a system track that fits one request; a longer track is separated locally. If the trial does not confirm them, User Story 5 leaves 1c. (#162)
- **FR-013**: Nothing may go to a cloud host before the one-time consent for that host. (FR-67, #465)
- **FR-014**: The engines used for text and for speakers MUST be saved with the call and be visible in it.

**Failures**

- **FR-015**: When the text is recognised and separation fails, the call MUST be ready, not "failed": its text is shown with one "Other party", the reason, and a repeat of the separation alone. The recording MUST be kept. (FR-62, FR-65)
- **FR-016**: Local separation MUST stop after 30 minutes per hour of recording and count as failed. (FR-82)
- **FR-017**: A crash or stop inside separation MUST NOT damage the recording, the previous transcript or other calls. (NFR-15)
- **FR-018**: While a call is processed again, its previous transcript MUST stay in place until the new one is complete.
- **FR-019**: Separation MUST NOT delay dictation or the start of a new recording.

**Corrections**

- **FR-020**: The user MUST be able to merge one other party into another after a confirmation that names both; "Me" cannot be merged. (FR-74)
- **FR-021**: A merge MUST change all lines at once or none, survive a restart, and apply to copies and later exports.
- **FR-022**: Merging MUST be refused with a reason while the call is being recorded or processed.
- **FR-023**: Renaming MUST work for each other party as in 1a. (FR-73)
- **FR-024**: Processing with separation MUST reset the names of the other parties, keep the name of "Me", and say so before it starts. Merges are reset in the same way.
- **FR-025**: The user MUST be able to state the number of people on the other side and have the speakers separated again without a new recognition; the result has at most that many. The names and merges are reset as in FR-024. A failed repeat MUST leave the transcript as it was.
- **FR-026**: Each other party MUST differ by its name as well as by colour, and all actions MUST work from the keyboard.

**Privacy**

- **FR-027**: Logs MUST NOT hold text, sound, names given by the user, or voice data. (NFR-04, FR-20)
- **FR-028**: Data that describes a voice MUST be dropped when separation ends; it is neither saved nor compared between calls.
- **FR-029**: The licence and source of every model and library added MUST be listed with the app's third-party notices, and only those that allow free distribution may be used. (NFR-21)

### Key Entities

- **Speaker**: a person within one call: "Me" or an other party with a number, a shown name and a colour. It has no link to speakers of other calls.
- **Line**: a piece of recognised text with its start, end and one speaker.
- **Separation result**: which method was used, whether it succeeded, and the reason if not.
- **Speaker models**: downloaded files with a size, licence, version and state (absent, downloading, ready, damaged).

## Success Criteria *(mandatory)*

- **SC-001**: On open recordings of real conversations with 2–3 people on the other side, speech given to a wrong person, missed or invented is at most 20 % of speech time. (success criterion 2, CA-1)
- **SC-002**: On the test set and two real 10-minute calls labelled by hand by the owner, "Me" or "other party" is right for at least 95 % of speech time. (success criterion 2)
- **SC-003**: Of 10 one-to-one test calls of at least 10 minutes, at least 9 show exactly one other party.
- **SC-004**: Speakers of a one-hour call are separated on the owner's PC within 30 minutes, and a dictation made meanwhile gives its text without an error.
- **SC-005**: In every tested failure (a missing or damaged model, a time-out, a full disk, a stopped app) the recording is intact and a repeat succeeds.
- **SC-006**: With local separation and the network watched, no byte of the call leaves the computer for it.
- **SC-007**: The installed app without the downloaded models stays within 100 MB. (NFR-09)
- **SC-008**: The user merges two wrongly split people in at most 15 seconds from the open transcript.

**Where each is checked**: SC-005, SC-006 and SC-007 by automatic tests; SC-001 and SC-003 by a measurement on open recordings outside the ordinary checks; SC-004 on the owner's PC; SC-002 and SC-008 by the owner.

## Assumptions

- Most of the owner's calls are one-to-one, so a needless split is the worse mistake; the tuning favours fewer people when in doubt.
- Accuracy is tuned on open recordings of real conversations, not on synthetic speech (#173). If no Russian recording with several speakers is found, Russian is judged on the owner's two labelled calls only.
- "Not in 1c" follows earlier decisions and is not asked again.
- The values of SC-003 and SC-008 are proposals, to be adjusted after the trials.
- New libraries need the owner's approval when 1c starts (#178); the trials supply their licences and size.
- Translations saved with a call (spec 009) belong to lines: a merge keeps them, a new processing makes them anew.
