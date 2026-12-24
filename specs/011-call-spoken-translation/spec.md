# Feature Specification: Call Mode 3a — I Hear the Other Party in My Language

**Feature Branch**: `011-call-spoken-translation` (spec directory; work happens on `main` per project rules)

**Created**: 2026-12-23

**Status**: Roast round 1 (`reviews/1.md`, NOT_READY) worked in, with the owner's answers #488–#494; not reviewed again; trials 1–3 come before planning

**Input**: `/speckit-specify` was started with "3". Read as stage 3 of the call-translation plan, which consists of three separate specs; this is the first of them: "3a: the other party's speech is voiced in my language in my headphones."

**Source requirements**: `docs/briefs/call-translation/perevod-analiz-i-trebovaniya.md` П-30…П-36, П-08 (the voicing part), П-12, ПН-02, ПН-04, ПН-05, ПН-06 and the owner's decisions in its section 0. In `docs/requirements.md` v7 this touches FR-34, FR-36, FR-39, FR-41, FR-46, FR-51, FR-67, FR-80, FR-82, FR-84, NFR-04, NFR-08 and NFR-22, and decisions #178 and #468. The brief's requirements get FR/NFR numbers in `docs/requirements.md` before planning.

**Prerequisites**: spec 009 (2a, translated subtitles) works on the owner's PC; 3a voices the translation that 2a makes. The owner's server returns finished speech for a text, including Russian; that change is made outside this repository.

**Trials**, four: trials 1–3 come before planning, trial 4 before the Windows 10 part. They do not wait for 1b and 2a: trial 1 is a script over recordings and waits only for the server; trials 2–4 use a small test program on the owner's PC. Results are written to `research.md` here.

1. **Delay**: the whole chain on a 10-minute recording with both sides speaking, all requests on the same server, for Spanish and English into Russian. It reports the median, the 90th percentile and the maximum, from the end and from the beginning of a phrase, and how long the voice is against the original. It passes if SC-001 holds and the owner accepts the result by ear.
2. **Own sound**: call sound is captured without the sound Voicen itself plays, also after a change of the default device in mid-call and with voicing switched on and off during a recording. It passes if a known signal played by Voicen is not found in the captured sound and the recording has no gap. The oldest Windows build on which it works is written down.
3. **Quiet original**: in the set-up that passed trial 2, the other party is made quieter in the headphones, at silent, at the default and at full. The level of the captured sound and the share of wrong words are compared. It passes if SC-005 holds at the default volume. Voicen is also ended by force while the original is lowered, and what happens to the volume is recorded.
4. **Second device on Windows 10** (on the owner's Windows 10 PC with two output devices): the voice plays through a second output device. It passes if the owner follows a 10-minute recording with devices they own, without loudspeakers, and the voice is absent from the captured sound. A virtual audio cable is not an option, because it stays excluded.

**Stop point**: if trial 1 shows a delay the owner finds intolerable, or trial 2 has no working way on Windows 11, planning stops. The owner then chooses between speeding up the chain, another service, and staying with subtitles. If trial 2 fails on Windows 11, the second output device of FR-008 is tried there before planning stops. If trial 3 fails, 3a goes on without lowering: the original stays at full volume, the voice has a volume of its own, and the owner confirms by ear that this suits them (decisions #491). Planning for Windows 11 does not wait for trial 4: voicing on Windows 10 is a separate last part, started when trial 4 has passed (#492). If trial 4 fails, what Windows 10 gets returns to the owner.

**Not in 3a**: my own voice translated for the others and a virtual microphone (3b); a voice made from a voiceprint (3c); streaming "voice to voice" services; a different voice for each person on the call; capturing one chosen program instead of the system sound.

## Clarifications

### Session 2026-12-23

- Q: Is the exclusion of spoken simultaneous translation lifted (FR-001)? → A: for 3a only; it stays for 1a–1d, and voice cloning and a virtual audio cable stay excluded. (decisions #484)
- Q: What is offered on Windows 10, if Voicen's own sound cannot be kept out of the capture there (FR-008)? → A: voicing through a second output device. (#485)
- Q: When is the original lowered (FR-011)? → A: only while the translation sounds. (#486)

### Session 2026-12-24 (after roast round 1)

- Q: How late may the voice start after the end of a phrase (SC-001)? → A: at most 8 s for 9 phrases of 10, of which voicing adds at most 2 s; trial 1 confirms it. (#488)
- Q: What happens to a phrase that is not voiced and falls under the voice of an earlier one (FR-004)? → A: it is marked in the subtitles; the default volume keeps the original intelligible. (#489)
- Q: The network fails while a translation that has arrived is sounding (FR-013)? → A: it is played to its end, then the original returns within 2 s. (#490)
- Q: What if the original cannot be lowered without spoiling recognition (trial 3)? → A: 3a goes on without lowering, with a separate volume for the voice, if the owner accepts it by ear. (#491)
- Q: Does Windows 11 wait for the Windows 10 part (FR-008)? → A: no, Windows 10 is a separate last part; the owner has a PC for trial 4. (#492)
- Q: Must voicing work without the subtitle window (FR-004)? → A: no, Subtitles stay on and their window shows the marks. (#493)
- Q: May voicing run over loudspeakers (FR-007)? → A: yes, after a warning. (#494)

## User Scenarios & Testing *(mandatory)*

### User Story 1 - I hear the other party in my language (Priority: P1)

On a call with Spanish speakers the user turns on "Voice the other party" and hears each phrase in Russian in the headphones, without having to read.

**Why this priority**: it is the reason for the stage; without it the rest has no use.

**Independent Test**: play a recorded Spanish conversation as system sound with voicing on; every phrase is heard in Russian, in order.

**Acceptance Scenarios**:

1. **Given** my language is Russian and voicing is on, **When** the other party finishes a Spanish phrase, **Then** its Russian translation sounds in the chosen headphones.
2. **Given** voicing is on, the other party's language is "auto" and no translation is sounding, **When** the other party speaks Russian, **Then** nothing is voiced and the original is heard as usual.
3. **Given** subtitles and voicing are both on, **Then** the voiced words are the same translation as the one shown.
4. **Given** voicing is on, **When** I turn it off in the middle of a phrase, **Then** the voice stops within 1 s and the original is at full volume.

---

### User Story 2 - The voice does not come back as speech (Priority: P1)

The voiced translation is only for the user's ears. It is not recognised, translated again or recorded.

**Why this priority**: otherwise the translation translates itself in a loop and spoils the call's record.

**Independent Test**: 10 minutes of voiced conversation with recording on; search the subtitles, the transcript and the system track for the voice.

**Acceptance Scenarios**:

1. **Given** headphones, and voicing and recording are on, **When** 10 minutes of conversation pass, **Then** no voiced phrase is in the subtitles, the transcript or the recorded tracks.
2. **Given** the chosen output device is loudspeakers or its kind is unknown, **When** I turn voicing on, **Then** I am warned that the microphone can pick the voice up, that it can appear among my phrases and that the others may hear it, and voicing starts only if I go on.
3. **Given** Windows 10 needs a second device for the voice, **When** I choose the device that call mode captures, **Then** voicing does not start and I am told to choose another one.
4. **Given** Windows 10 and a second device for the voice, **When** 10 minutes of conversation pass, **Then** the result is the same as in scenario 1.
5. **Given** the voice sounds in a second device on Windows 10, **When** that device becomes the Windows default in mid-call, **Then** the voice stops before the capture moves to it, and I am told why.

---

### User Story 3 - A failure never leaves me in silence (Priority: P1)

If translation or voicing fails, the user hears the other party at once, as without Voicen.

**Why this priority**: a missed phrase in a live call cannot be asked for again without disturbing it.

**Independent Test**: cut the network while a phrase sounds, while its sound is arriving and between phrases, and time how soon the original is at full volume.

**Acceptance Scenarios**:

1. **Given** the original is quiet under a sounding translation, **When** the service stops answering, **Then** a phrase that has fully arrived is played to its end, the original is at full volume within 2 s after the voice stops, and a mark shows that voicing does not work.
2. **Given** voicing has failed, **When** the service answers again, **Then** voicing resumes with new phrases, without reading out the missed ones.
3. **Given** voicing fails, **Then** the recording, the subtitles and the call go on.
4. **Given** the original is quiet, **When** Voicen closes or crashes, **Then** the other party's volume is back within the time of FR-012.

---

### User Story 4 - The voice does not fall behind (Priority: P2)

In a long call with fast speech the voice stays close to the conversation.

**Why this priority**: a growing lag makes the voice useless after some minutes, but a short call works without it.

**Independent Test**: 60 minutes of continuous speech; compare the lag at the start and at the end.

**Acceptance Scenarios**:

1. **Given** phrases come faster than they can be voiced, **When** the lag passes the limit of FR-015, **Then** the voice speeds up without becoming unintelligible.
2. **Given** speeding up is not enough, **Then** the oldest waiting phrases are skipped, a mark shows it, and their text stays in the subtitles.
3. **Given** the other party has stopped and the voice is still speaking, **Then** I see that the translation is still sounding, so I do not interrupt too early.

---

### User Story 5 - I set the voice, the volume and the address (Priority: P2)

The user picks a pleasant voice for the language, sets how loud the original is and decides where the text to be voiced goes.

**Why this priority**: the first call works with defaults plus one address; comfort comes next.

**Independent Test**: change the voice, the volume and the address between two phrases and check the next phrase.

**Acceptance Scenarios**:

1. **Given** voicing is turned on for the first time, **Then** a neutral ready-made voice is used and the original under it is quiet.
2. **Given** I listen to a sample and choose another voice for Russian, **Then** the next phrase uses it, and the choice is kept for Russian after a restart.
3. **Given** the voicing address is a cloud one, **When** I turn voicing on for the first time, **Then** I am asked for consent, and nothing is sent before I agree.
4. **Given** my own server does not answer, **Then** no text is sent to a cloud address in its place.

### Edge Cases

- A phrase that is not voiced (already in my language, late, failed or skipped) was said while another translation sounded: it was heard only at the lowered volume, and it is marked in the subtitles (FR-004).
- The voice plays over loudspeakers and the microphone picks it up: it can appear as my phrase, in the subtitles, the transcript and the microphone track, and be translated as text. It is not voiced again, because my own phrases are never voiced.
- Subtitles are turned off while voicing is on: voicing is turned off too.
- The headphones are unplugged during the call: voicing stops with a mark; the voice does not move to loudspeakers by itself.
- Windows 10 and only one output device: voicing cannot be turned on, and the reason is shown; translated subtitles work.
- Several people speak at once: their phrases are voiced one after another by one voice.
- Music or a notification is in the system sound: only what was recognised as speech is voiced.
- I speak or dictate while the translation sounds: the voice goes on; my speech is recognised as usual.
- The chosen device comes back during the call: voicing resumes by itself with new phrases.
- A phrase mixes two languages: it counts as one language, as in 2a, so the part in my language may be voiced too.
- The service has no voice for my language: voicing cannot be turned on, and the reason is shown.
- The service returns empty or broken sound: the phrase is skipped with a mark; repeated failures count as an outage (FR-023).
- A translation is late or missing in 2a: there is nothing to voice, and the original is heard at full volume.
- Call mode is turned off while the voice speaks: it stops at once, and the volume returns.

## Requirements *(mandatory)*

### Functional Requirements

**Voicing**

- **FR-001**: The system MUST offer a "Voice the other party" switch, off by default, which voices the other party's phrases in the user's language. (П-30) This is spoken simultaneous translation, which the owner allowed for 3a only (decisions #484). If an address, a consent or an output device is missing, the switch stays off and leads to the missing setting.
- **FR-002**: The voice MUST sound only in the output device the user chose for it. If the device disappears, voicing stops with a notice and does not move to another device; when it returns, voicing resumes with new phrases. (П-30)
- **FR-003**: A voiced phrase MUST be the same translation that 2a produced for the subtitles; it is not translated a second time. (П-36)
- **FR-004**: Voicing needs Subtitles on and MUST turn the translation of the other party's phrases on for itself, whatever the display mode of 009 FR-006. A phrase that has left the subtitle window is still voiced. The marks of FR-013, FR-015 and FR-016 are shown in the subtitle window. Turning Subtitles off turns voicing off. (decisions #493) Phrases already in the user's language and the user's own phrases MUST NOT be voiced. "Already in the user's language" is decided as in 009 FR-005; when one fixed language is chosen for the other party it is not detected, so the settings recommend "auto" for mixed calls. A translation equal to its original is not voiced. A phrase that is not voiced and was said while another translation sounded MUST be marked in the subtitles. (#489)
- **FR-005**: Turning voicing or call mode off MUST silence the voice and restore the original's volume within 1 s.

**No loop**

- **FR-006**: The voice MUST NOT get into recognition, subtitles, the transcript or the recorded system track. (П-31) With loudspeakers this holds for the captured system sound only; what the microphone picks up there is accepted by the owner after the warning of FR-007. (decisions #494)
- **FR-007**: When the output is not known to be headphones, the system MUST warn before voicing starts that the microphone can pick the voice up, that the voice can then appear among the user's own phrases and in the recording, and that the other participants may hear it; it recommends headphones. Voicing starts after the user goes on. The answer is remembered for that device, and the warning stays readable in the settings. (decisions #494)
- **FR-008**: Where Windows cannot keep Voicen's own sound out of the captured sound (the brief reports this for Windows 10; trial 2 checks it), voicing MUST work through a second output device, different from the output device that call mode captures (the Windows default). The system MUST explain why it is needed. The rule holds during the whole call: voicing does not start while both are the same device, and if the captured device becomes the voice's device, the voice stops before the capture opens it, with a notice. The system decides by whether the exclusion works on this PC, not by the name of the Windows version. FR-006 holds there too. Voicing on Windows 10 is a separate last part of 3a; until it is ready, the switch is unavailable there and shows the reason. (decisions #485, #492)

**The original's volume**

- **FR-009**: The user MUST be able to set the volume of the original (the sound of all programs other than Voicen on the device that call mode captures) under the translation from silent to full; the default is quiet but leaves the original intelligible under the voice. The "silent" setting says that phrases which are not voiced will then not be heard. (П-32, decisions #489) If trial 3 fails, a volume of the voice replaces this setting, and FR-010 to FR-012 and SC-005 do not apply. (#491)
- **FR-010**: Lowering the original MUST NOT change the recorded track or make recognition worse. (П-32)
- **FR-011**: The original MUST be lowered only while a translation sounds, and return to its volume when no voiced phrase is sounding or about to follow at once. (decisions #486)
- **FR-012**: The original's volume MUST return to what it was when voicing ends for any reason. After a crash or a forced end of Voicen it is back within 5 s without any action by the user; after a loss of power, at the next start of Voicen. A volume the user changed meanwhile is kept. When the captured device changes, the lowering is undone on the old one and applied on the new one.

**Failure and lag**

- **FR-013**: When translation or voicing does not work, a phrase whose sound has fully arrived is played to its end. The original MUST be at full volume within 2 s after the voice stops, whether that phrase has ended or its sound has stopped arriving in the middle. The original is never held lowered while waiting for a request. A mark MUST be shown when a time limit passes or the connection fails, with one notice per outage. (decisions #490) Voicing resumes by itself with new phrases. (П-34)
- **FR-014**: A failure of voicing MUST NOT stop or damage the recording, the subtitles or the call. (ПН-05)
- **FR-015**: Phrases MUST be voiced in the order they were said. Lag is the time from the last moment of speech in a phrase to the start of its voice. A phrase waits for an earlier one only until that one is translated, failed or late (009 FR-010). Above 10 s speech is sped up, to at most 1.3 times, until the lag is below 8 s, the ordinary delay of SC-001. Above 15 s the oldest waiting phrases are skipped with a mark until the next one is below 10 s. A phrase already sounding is not cut. Skipped phrases stay in the subtitles. (П-35)
- **FR-016**: While a translation sounds, the system MUST show it. (brief, risks)

**Voice, address, consent**

- **FR-017**: The user MUST be able to choose a ready-made voice for their language and hear a sample; the choice is kept per language. The voice is chosen from the list the service gives or, if it gives none, typed by name. Until one is chosen, the owner's server uses the neutral voice named in trial 1; at another address voicing asks for a voice. No voice is made from a real person's speech. (П-33)
- **FR-018**: Voicing MUST have its own address, key and model, separate from recognition and translation, and work with OpenAI-compatible services as the other engines do. The check button plays a sample in the user's language and shows the reason when a voice, a language or a key is refused. Keys are stored as the other keys are. (П-08)
- **FR-019**: The rules of 2a for own and cloud addresses MUST apply to voicing: the place the text goes to is visible, and nothing switches from an own server to a cloud one by itself. Text for voicing is a kind of data of its own: consent is asked before the first sending to a cloud host, also when that host already receives text for translation. A sample and a check send only a built-in phrase, follow FR-002, FR-006 and FR-008, and need the same consent. A changed address applies from the next phrase, after its consent. (П-12, ПН-04)
- **FR-020**: Only the translated text MUST be sent for voicing, never the call's sound.
- **FR-021**: Logs and crash records MUST NOT contain phrases, voiced sound or keys. The log MUST hold, for each phrase, the time from the end of speech to the first sound, the speed, and whether it was voiced, skipped or failed and why; and the start and end of voicing, each lowering and restoring, and device changes. Voiced sound MUST NOT be kept after it has been played. (ПН-04)
- **FR-022**: For a paid service with a known price, the system COULD show the approximate cost of voicing a call; it is not part of the first plan. (ПН-06)
- **FR-023**: A phrase whose sound has not started to arrive 5 s after it was sent has failed. Three failures in a row, or a refused key, are an outage: one notice with the reason. During an outage only the newest phrase is tried and older waiting ones are skipped; the first success ends it.
- **FR-024**: Turning voicing on or off during a call MUST NOT leave a gap in the recorded tracks or change their timing. The way of capture used with voicing MUST keep FR-39, FR-41 and FR-46 of `docs/requirements.md`.

### Key Entities

- **Voiced phrase**: a translated phrase of the other party with its place in the order and its state: waiting, sounding, voiced, skipped or failed. It exists only during the call.
- **Voicing settings**: the switch, output device, volume of the original, address, key and model.
- **Voice choice**: one ready-made voice per language.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: For 9 phrases of 10 that do not wait behind another phrase, the voice starts within 2 s after the translated text is ready and within 8 s after the last moment of speech. Trial 1 confirms or changes both numbers. (ПН-02, decisions #488)
- **SC-002**: In 60 minutes of continuous speech, the average lag of the last 10 minutes is at most 1 s above that of the first 10, the lag is never above 15 s plus the length of the phrase being voiced, and at most 10 % of phrases are skipped. The recording and its speech rate are named with the result. (ПН-02, П-35)
- **SC-003**: In 10 minutes of voiced conversation in headphones, no voiced phrase is found in the subtitles, the transcript or the recorded system track, on Windows 11 and, with the last part, on Windows 10 with a second device, also after a change of the default device. It is checked by the text and by comparing the system track with the played voice; trial 2 sets the limit. (П-31)
- **SC-004**: The network is cut (a) while a phrase that has fully arrived is sounding, (b) while the sound of a phrase is arriving, (c) between phrases. The other party is at full volume within 2 s after the voice stops in (a) and (b) and stays at full volume in (c), in 10 tries of 10 each. (П-34)
- **SC-005**: On the same test recording, the share of wrongly recognised words with the original lowered is at most 1 percentage point above that without lowering. (П-32)
- **SC-006**: The recording and transcript are complete after each forced failure of voicing. (ПН-05)
- **SC-007**: The owner takes part in a real 30-minute call in headphones, follows it by ear, and no loop occurs.
- **SC-008**: In 10 forced ends of Voicen out of 10 during a sounding phrase, the original is back at its volume within the time of FR-012.

**Where each is checked**:

- Automatic tests with a stand-in service and a stand-in output: order, speed-up, skipping, failures and outages, consent, no switch to the cloud, nothing private in the log, nothing kept on disk (FR-003 to FR-005, FR-013 to FR-015, FR-019 to FR-021, FR-023), SC-004 and SC-006.
- Interface tests: the switch, settings, voice choice, warnings and marks (FR-001, FR-007, FR-016 to FR-018).
- The owner's PC with test recordings, outside CI: FR-002, FR-006, FR-008 to FR-012, FR-024, SC-001 to SC-005 and SC-008.
- The owner: SC-007.

The threshold of SC-004 was proposed in the brief; the brief's 4 s for SC-001 was replaced by the owner (#488). The other numbers here, in the requirements and in the criteria, are proposals of this spec, to be confirmed after the trials.

## Assumptions

- With headphones only the user of Voicen hears the voice and the others on the call notice nothing. With loudspeakers the others may hear it.
- The language pairs are those of 2a: Russian with Spanish and Russian with English.
- The user usually wears headphones. Loudspeakers are allowed after a warning; Voicen cannot prove which one it is.
- One neutral voice speaks for everyone on the other side; telling people apart by voice may come after 1c.
- The owner's server comes first; a cloud service is another address with consent.
- The neutral Russian voice is chosen by ear during trial 1. The licence of any speech model on the server is checked by whoever runs the server; Voicen ships no such model.
- Voice cloning and a virtual audio cable stay excluded. On Windows 10 the second output device is one the user already has; Voicen installs none.
