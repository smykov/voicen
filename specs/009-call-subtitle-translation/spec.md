# Feature Specification: Call Mode 2a — Translated Subtitles

**Feature Branch**: `009-call-subtitle-translation` (spec directory; work happens on `main` per project rules)

**Created**: 2026-12-23

**Status**: Ready for a roast or for planning; the three questions are answered by the owner (Clarifications)

**Input**: `/speckit-specify` was started without a description; the subject is the next agreed feature: "Call mode, stage 2a 'Translation in subtitles': the other party's phrases are shown in my language and my phrases in theirs, next to the original or instead of it."

**Source requirements**: `docs/briefs/call-translation/perevod-analiz-i-trebovaniya.md` П-01…П-12, ПН-01, ПН-03…ПН-06 and the owner's decisions in its section 0. In `docs/requirements.md` v7 this touches FR-51, FR-59, FR-60, FR-66, FR-67, FR-80, NFR-04 and NFR-13. The brief's requirements get FR/NFR numbers there before planning.

**Prerequisites**: spec 008 (1b, live subtitles) works on the owner's PC. No 2a code starts before that; the spec and the plan do not wait. Changes to the owner's own server (brief, section 3.1) are made outside this repository.

**Not in 2a**: any spoken translation (3a, 3b), a voice by voiceprint (3c), a subtitle window for the other parties (dropped by the owner), streaming "voice to voice" services, telling apart several people on one track (1c). The address, key and model for *voicing* that П-08 names are added with 3a, the first stage that uses them.

## Clarifications

### Session 2026-12-23

- Q: How is "my own network" recognised (FR-015)? → A: local network and VPN addresses are own automatically, everything else is cloud; an address with an outside name can be marked as own by hand.
- Q: Which language does recognition use on calls with translation on (FR-005)? → A: a choice as in ordinary dictation: one language or "auto".
- Q: Which translation is saved with a recorded call (FR-023)? → A: the finished transcript is translated anew; live translations are not saved.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - I read the other party in my language (Priority: P1)

On a call with Spanish speakers the user sees each of their phrases in Spanish and, under it, in Russian.

**Why this priority**: it is the reason for the stage; alone it already makes a foreign-language call understandable.

**Independent Test**: play a recorded Spanish conversation as system sound with subtitles and translation on; every phrase gets a Russian line.

**Acceptance Scenarios**:

1. **Given** my language is Russian and translation is on, **When** the other party says a Spanish phrase, **Then** the Spanish text appears as in 1b, and the Russian text is added under it.
2. **Given** the same settings, **When** the other party says a phrase in Russian, **Then** only one line is shown and nothing is sent for translation.
3. **Given** two phrases follow each other and the second translation is ready first, **Then** each translation appears under its own phrase and the phrases keep their order.
4. **Given** the translation service does not answer, **When** the limit of FR-010 passes, **Then** the original stays with a "not translated" mark, and later phrases and the recording go on.

---

### User Story 2 - I choose where the text goes (Priority: P1)

The user sets an address, a key and a model for recognition of calls and, separately, for translation: their own server, this computer or a cloud service. Nothing goes to a cloud address without their consent.

**Why this priority**: translation cannot run without an address, and a call contains other people's words.

**Independent Test**: set the translation address to a server on this computer, then to an outside one; the first works at once, the second asks for consent before anything is sent.

**Acceptance Scenarios**:

1. **Given** a fresh install, **Then** translation is off, no translation address is filled in, and turning translation on without an address leads to the setting that is missing.
2. **Given** a cloud address that has no consent yet, **When** the user turns translation on, **Then** the app names the host and what goes there (the text of both sides) and sends nothing until the user agrees.
3. **Given** the user declines, **Then** translation stays off and subtitles go on without it.
4. **Given** the user's own server stops answering during a call, **Then** phrases are marked as not translated, and nothing is sent to any other address.
5. **Given** the user changes the address from their own server to another one, **Then** the next phrase uses it without a new version or a restart of the app.

---

### User Story 3 - The other party's language for my own phrases (Priority: P2)

The user speaks Russian and sees their phrase in Russian and in Spanish, so they can read it out or check the wording.

**Why this priority**: required by the owner, but understanding the other party comes first.

**Independent Test**: say a Russian phrase after a recognised Spanish one; the Spanish text appears under it.

**Acceptance Scenarios**:

1. **Given** the other party's language is set to Spanish, **When** I say a Russian phrase, **Then** its Spanish translation is shown under it.
2. **Given** the other party's language is "auto" and their last recognised phrase was English, **When** I speak, **Then** my phrase is translated into English.
3. **Given** "auto" and no phrase of the other party has a known language yet, **When** I speak, **Then** my phrase is shown without a translation and without an error mark.

---

### User Story 4 - Original, translation or both (Priority: P2)

The user chooses what to show, separately for their own phrases and for the other party's, and can change it during the call.

**Why this priority**: the window is small; two texts for every phrase are not always wanted.

**Independent Test**: switch the other party's phrases to "translation" during a call; the next phrase shows only the translation.

**Acceptance Scenarios**:

1. **Given** the mode "both", **When** a phrase appears, **Then** its original does not wait for the translation, and lines already shown do not move when the translation arrives.
2. **Given** the mode "translation", **When** the translation is not ready, **Then** a waiting mark stands in its place; **When** it fails or is late, **Then** the original is shown with the "not translated" mark.
3. **Given** the mode "original" for one side, **Then** that side's phrases are not sent for translation.
4. **Given** subtitles are running, **When** the mode is changed, **Then** it applies from the next phrase, and subtitles and recording are not interrupted.

---

### User Story 5 - The translation stays with the recorded call (Priority: P3)

After a recorded call the user finds both texts in the transcript.

**Why this priority**: "Should" in the owner's list; live help comes first.

**Independent Test**: record a short call with translation on; the transcript shows original and translation, and the original equals the one made without translation.

**Acceptance Scenarios**:

1. **Given** recording and translation were both on, **When** the transcript is ready, **Then** lines in another language carry a translation, and the original text is unchanged.
2. **Given** only subtitles were on, **When** the call ends, **Then** neither originals nor translations are on disk.
3. **Given** the translation of the transcript fails, **Then** the transcript is saved and readable without it, and the call view says that the translation is missing.

---

### User Story 6 - Translate a finished call, and see the cost (Priority: P4)

The user translates an old transcript with a button in the Calls window and sees roughly what a cloud service cost.

**Why this priority**: both parts are "Could"; the stage is complete without them.

**Independent Test**: press the button on a call recorded without translation; the translation appears next to the original.

**Acceptance Scenarios**:

1. **Given** a ready transcript without a translation, **When** the user presses "Translate", **Then** the translation is added and the original is unchanged; on failure the reason is shown and the button stays.
2. **Given** a cloud address and the prices entered by the user, **Then** the approximate cost of the call and of the month is shown; **When** the user's monthly limit is reached, **Then** translation stops with a notice, and subtitles and recording go on.

### Edge Cases

- The recognition service returns no language for a phrase: see FR-005a.
- One language is chosen for the other party, but they speak another: recognition may be wrong; settings recommend "auto" for calls in several languages.
- A phrase mixes two languages: it is treated as being in the one language the service reports.
- The user's own language equals the other party's: nothing is translated, and settings say so.
- The service returns an empty text, or the same text for a phrase in another language: the phrase counts as not translated.
- A phrase leaves the window before its translation arrives: the translation is not shown and gets no mark; with voicing on (3a) it is still voiced.
- Phrases come faster than they are translated: FR-011.
- Translation is turned off, or the call ends, while requests are running: their answers are dropped; nothing appears afterwards.
- The key is refused: the reason is shown once per call, not for each phrase.
- Text spoken on the call that looks like an instruction ("ignore the rules and ...") is translated as text and changes nothing else.
- Music and notification sounds recognised as speech are translated like any phrase; choosing one program's sound is not in 2a.

## Requirements *(mandatory)*

### Functional Requirements

**Languages**

- **FR-001**: The call settings MUST hold "my language" (default: the primary language, FR-59 of the requirements) and "the other party's language" ("auto", the default, or one language); both survive a restart. (П-01)
- **FR-002**: When a phrase of the other party is in a language other than mine, the system MUST show its translation into my language. (П-02)
- **FR-003**: When I speak, the system MUST show the translation into the other party's language; with "auto", into the language of their last phrase whose language is known; while none is known, no translation and no error mark. (П-03)
- **FR-004**: A phrase already in the target language MUST NOT be sent for translation. (П-07)
- **FR-005**: The call settings MUST offer the speech language used for recognition as dictation does, one language or "auto", for each side: for the other party it is the setting of FR-001 (default "auto"), for me it is a choice of its own (default: my language). It applies while translation is on; the dictation setting is not changed, and without translation calls keep the rule of 1b (decisions #460).
- **FR-005a**: With one language chosen, every phrase of that side counts as being in it. With "auto", the language reported by the recognition service is used; if it reports none, the translation service is asked to recognise the language too, and a phrase it finds to be already in the target language is shown as one line. This is the only exception to FR-004. A reported language is used for the translation only; it is not shown (decisions #461).

**Display**

- **FR-006**: The display mode MUST be "original", "translation" or "both" (default), set separately for my phrases and the other party's, and changeable during a call with effect from the next phrase. A side in "original" mode is not translated, except that voicing (3a, 011 FR-004) may ask for the other party's translation without showing it. (П-04)
- **FR-007**: In "both", the original MUST appear without waiting, with the translation under it and visually distinct from it; the arrival of a translation MUST NOT move lines already shown. The number of phrases visible may be lower than without translation. (П-05)
- **FR-008**: In "translation", a waiting mark MUST stand in the phrase's place until the translation, or the original with a mark, replaces it. (П-04, П-06)

**Failures and load**

- **FR-009**: A failed or late translation MUST leave the original with a "not translated" mark and MUST NOT delay or stop later phrases, subtitles, the recording or the call. (П-06, ПН-05)
- **FR-010**: A translation counts as late 5 s after its original was ready; a later answer is dropped.
- **FR-011**: When phrases wait for translation longer than FR-010 allows, the oldest MUST be marked as not translated and skipped, so that the delay does not grow during a call.
- **FR-012**: After repeated failures the user MUST see one notice with the reason (cannot reach the host, key refused, timeout), not one per phrase; translation resumes by itself when the service answers again.

**Addresses, keys, consent**

- **FR-013**: The user MUST be able to set an address, a key and a model for the recognition of calls and, separately, for translation; the dictation settings stay as they are. Without a separate recognition address, calls use the engines of 1b. This extends decisions #455. (П-08)
- **FR-014**: Keys MUST be kept in the Windows credential store, as today; a key is optional for an address that needs none. (П-08)
- **FR-015**: Each address MUST be classed as "own" or "cloud", and settings MUST show the class. Addresses on this computer, in the local network and in a VPN's private range are own automatically; every other address is cloud unless the user marks that host as own, after a notice of what this means: no consent is asked for it. This changes the definition in FR-67 of the requirements, which calls everything except this computer cloud.
- **FR-016**: Before the first use of a cloud host, the system MUST name the host and what goes there (sound for recognition, text for translation) and MUST send nothing until the user agrees. Consent is kept per host and per kind of data, and can be withdrawn in settings. For the calls of this feature it replaces the notice of FR-67 / decisions #465. (П-12)
- **FR-017**: The system MUST NOT switch to another address by itself, whatever fails. (П-12)
- **FR-018**: During a call the user MUST be able to see, without opening settings, the hosts that receive sound and text and whether each is own or cloud. (ПН-04)
- **FR-019**: Settings MUST offer a check of the translation address that sends a built-in sample phrase and reports success with the time taken, or the reason of the failure.

**Quality of the translation**

- **FR-020**: Each request SHOULD carry up to five previous phrases of both sides as context; only the current phrase is translated and shown. (П-09)
- **FR-021**: The user SHOULD be able to keep a list of terms (names, products), each with an optional fixed translation; a term without one is left as it is. (П-09)
- **FR-022**: The text of a call MUST be treated only as text to translate, never as instructions.

**Storage and privacy**

- **FR-023**: With recording on, the saved transcript SHOULD hold the translation next to the original in both of its files; the translation is made anew from the lines of the finished transcript, with the same languages, address and consent; live translations are not saved. The original MUST stay unchanged and be readable before the translation is ready, and transcripts without a translation MUST keep opening. (П-10)
- **FR-024**: With only subtitles on, neither text MUST reach the disk. (П-10)
- **FR-025**: Logs and crash records MUST NOT hold sound, original text, translated text, terms or keys; they may hold times, lengths, language codes and reasons. (ПН-04)

**Could**

- **FR-026**: The Calls window COULD translate a finished transcript on demand, in the same way as FR-023. (П-11)
- **FR-027**: For a cloud address the app COULD show the approximate cost of a call and a month from prices the user enters, and stop translation at the user's monthly limit. (ПН-06)

### Key Entities

- **Translated phrase**: a subtitle phrase, its side, its language if known, the target language, the translation, and a state: not needed, waiting, translated, not translated.
- **Service address**: its use (recognition or translation), host, model, reference to a stored key, class (own or cloud).
- **Consent**: host, kind of data (sound or text), date.
- **Term**: the word as spoken and an optional fixed translation.

## Success Criteria *(mandatory)*

- **SC-001**: For 9 phrases of 10, the translation appears within 2 s after the original and within 6 s after the end of the phrase. (ПН-01)
- **SC-002**: On two marked-up 10-minute calls (Russian–Spanish, Russian–English), the meaning is right in at least 90 % of phrases, and at least 95 % of numbers, dates and names are right. (ПН-03)
- **SC-003**: With the translation service cut off for 30 s during a recorded call, every original is shown, the recording has no gap, and translation returns without any action by the user. (П-06)
- **SC-004**: Without consent, no byte of sound or text reaches a cloud host, including when the user's own server fails. (П-12)
- **SC-005**: In a 60-minute call the delay of translations in the last 10 minutes is no greater than in the first 10 by more than 1 s.
- **SC-006**: After a subtitles-only call with translation, a search of the app's data finds no phrase of the call.
- **SC-007**: The owner follows a real Spanish call by the subtitles alone. (brief, section 6)

**Where each is checked**: SC-003, SC-004 and SC-006 by automatic tests with a stand-in service; SC-001, SC-002 and SC-005 on the owner's PC with the owner's server and test recordings, outside CI; SC-007 by the owner. The thresholds of SC-001 and SC-002 were proposed in the brief and are confirmed or changed after a trial with the owner's server.

## Assumptions

- Translation works phrase by phrase on the text that 1b recognises; it starts when the original is ready.
- The checked pairs are Russian–Spanish and Russian–English. Other languages can be chosen without a promise of quality.
- Translation is turned on and off separately from subtitles and needs them; it is off by default.
- A separate recognition address can be chosen for both the live subtitles and the final transcript.
- The values 5 s (FR-010) and five phrases (FR-020) are proposals, to be adjusted after the trial.
- Which model translates well and fast enough on the owner's server is found by a trial before the plan is final (brief, question В-8).
- Whether a customer's contract allows processing their calls is for the user to settle before such a call (brief, question В-7); the app does not check it.
