# Feature Specification: Call Mode 3a — I Hear the Other Party in My Language

**Feature Branch**: `011-call-spoken-translation` (spec directory; work happens on `main` per project rules)

**Created**: 2026-12-23

**Status**: Ready for the trials; the three questions are answered by the owner (Clarifications)

**Input**: `/speckit-specify` was started with "3". Read as stage 3 of the call-translation plan, which consists of three separate specs; this is the first of them: "3a: the other party's speech is voiced in my language in my headphones."

**Source requirements**: `docs/briefs/call-translation/perevod-analiz-i-trebovaniya.md` П-30…П-36, П-08 (the voicing part), П-12, ПН-02, ПН-04, ПН-05, ПН-06 and the owner's decisions in its section 0. The brief's requirements get FR/NFR numbers in `docs/requirements.md` before planning.

**Prerequisites**: spec 009 (2a, translated subtitles) works on the owner's PC; 3a voices the translation that 2a makes. The owner's server returns finished speech for a text, including Russian; that change is made outside this repository.

**Trials before planning**, four, each with a written result:

1. **Delay**: from the end of a phrase to the first sound of its translation, on the owner's server, for Spanish and English into Russian.
2. **Own sound**: call sound is captured without the sound Voicen itself plays, on each Windows version the product supports.
3. **Quiet original**: the other party is made quieter in the headphones while the captured sound, and so recognition, stays as good as before.
4. **Second device on Windows 10**: the voice plays through a second output device, stays out of the captured sound, and the user still hears both the call and the voice comfortably. The trial names the devices needed; a virtual audio cable is not one of them, because it stays excluded.

**Stop point**: if trial 1 shows a delay the owner finds intolerable, or trial 2 (on Windows 11) or 3 has no working way, planning stops. The owner then chooses between speeding up the chain, another service, and staying with subtitles. If only trial 4 fails, 3a goes on for Windows 11 and what Windows 10 gets returns to the owner.

**Not in 3a**: my own voice translated for the others and a virtual microphone (3b); a voice made from a voiceprint (3c); streaming "voice to voice" services; a different voice for each person on the call; capturing one chosen program instead of the system sound.

## Clarifications

### Session 2026-12-23

- Q: Is the exclusion of spoken simultaneous translation lifted (FR-001)? → A: for 3a only; it stays for 1a–1d, and voice cloning and a virtual audio cable stay excluded. (decisions #484)
- Q: What is offered on Windows 10, if Voicen's own sound cannot be kept out of the capture there (FR-008)? → A: voicing through a second output device. (#485)
- Q: When is the original lowered (FR-011)? → A: only while the translation sounds. (#486)

## User Scenarios & Testing *(mandatory)*

### User Story 1 - I hear the other party in my language (Priority: P1)

On a call with Spanish speakers the user turns on "Voice the other party" and hears each phrase in Russian in the headphones, without having to read.

**Why this priority**: it is the reason for the stage; without it the rest has no use.

**Independent Test**: play a recorded Spanish conversation as system sound with voicing on; every phrase is heard in Russian, in order.

**Acceptance Scenarios**:

1. **Given** my language is Russian and voicing is on, **When** the other party finishes a Spanish phrase, **Then** its Russian translation sounds in the chosen headphones.
2. **Given** voicing is on, **When** the other party speaks Russian, **Then** nothing is voiced and the original is heard as usual.
3. **Given** subtitles and voicing are both on, **Then** the voiced words are the same translation as the one shown.
4. **Given** voicing is on, **When** I turn it off in the middle of a phrase, **Then** the voice stops within 1 s and the original is at full volume.

---

### User Story 2 - The voice does not come back as speech (Priority: P1)

The voiced translation is only for the user's ears. It is not recognised, translated again or recorded.

**Why this priority**: otherwise the translation translates itself in a loop and spoils the call's record.

**Independent Test**: 10 minutes of voiced conversation with recording on; search the subtitles, the transcript and the system track for the voice.

**Acceptance Scenarios**:

1. **Given** voicing and recording are on, **When** 10 minutes of conversation pass, **Then** no voiced phrase is in the subtitles, the transcript or the recorded tracks.
2. **Given** the chosen output device is loudspeakers or its kind is unknown, **When** I turn voicing on, **Then** I am told that the microphone will pick the voice up and that headphones are needed.
3. **Given** Windows 10 needs a second device for the voice, **When** I choose the device the call sounds in, **Then** voicing does not start and I am told to choose another one.
4. **Given** Windows 10 and a second device for the voice, **When** 10 minutes of conversation pass, **Then** the result is the same as in scenario 1.

---

### User Story 3 - A failure never leaves me in silence (Priority: P1)

If translation or voicing fails, the user hears the other party at once, as without Voicen.

**Why this priority**: a missed phrase in a live call cannot be asked for again without disturbing it.

**Independent Test**: cut the network during a voiced conversation and time how soon the original is audible.

**Acceptance Scenarios**:

1. **Given** the original is quiet under a sounding translation, **When** the service stops answering, **Then** the original is at full volume within 2 s and a mark shows that voicing does not work.
2. **Given** voicing has failed, **When** the service answers again, **Then** voicing resumes with new phrases, without reading out the missed ones.
3. **Given** voicing fails, **Then** the recording, the subtitles and the call go on.
4. **Given** the original is quiet, **When** Voicen closes or crashes, **Then** the other party's volume does not stay lowered.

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

- The headphones are unplugged during the call: voicing stops with a mark; the voice does not move to loudspeakers by itself.
- Windows 10 and only one output device: voicing cannot be turned on, and the reason is shown; translated subtitles work.
- Several people speak at once: their phrases are voiced one after another by one voice.
- Music or a notification is in the system sound: only what was recognised as speech is voiced.
- I speak while the translation sounds: it goes on; my speech is recognised as usual.
- The service has no voice for my language: voicing cannot be turned on, and the reason is shown.
- The service returns empty or broken sound: the phrase is skipped with a mark; repeated failures count as an outage (FR-013).
- A translation is late or missing in 2a: there is nothing to voice, and the original is heard at full volume.
- Call mode is turned off while the voice speaks: it stops at once, and the volume returns.

## Requirements *(mandatory)*

### Functional Requirements

**Voicing**

- **FR-001**: The system MUST offer a "Voice the other party" switch, off by default, which voices the other party's phrases in the user's language. (П-30) This is spoken simultaneous translation, which the owner allowed for 3a only (decisions #484).
- **FR-002**: The voice MUST sound only in the output device the user chose for it. If the device disappears, voicing stops with a notice and does not move to another device. (П-30)
- **FR-003**: A voiced phrase MUST be the same translation that 2a produced for the subtitles; it is not translated a second time. (П-36)
- **FR-004**: Voicing MUST work with the subtitle window hidden. Phrases already in the user's language and the user's own phrases MUST NOT be voiced.
- **FR-005**: Turning voicing or call mode off MUST silence the voice and restore the original's volume within 1 s.

**No loop**

- **FR-006**: The voice MUST NOT get into recognition, subtitles, the transcript or the recorded system track. (П-31)
- **FR-007**: When the output is not known to be headphones, the system MUST warn before voicing starts that the microphone will pick the voice up. The user can go on after the warning.
- **FR-008**: Where Windows cannot keep Voicen's own sound out of the captured sound (the brief reports this for Windows 10; trial 2 checks it), voicing MUST work through a second output device, different from the one the call sounds in. The system MUST explain why it is needed and MUST NOT start voicing while both are the same device. FR-006 holds there too. (decisions #485)

**The original's volume**

- **FR-009**: The user MUST be able to set the volume of the original under the translation from silent to full; the default is quiet but audible. (П-32)
- **FR-010**: Lowering the original MUST NOT change the recorded track or make recognition worse. (П-32)
- **FR-011**: The original MUST be lowered only while a translation sounds, and return to its volume when no voiced phrase is sounding or about to follow at once. (decisions #486)
- **FR-012**: The original's volume MUST return to what it was when voicing ends for any reason, a crash of Voicen included.

**Failure and lag**

- **FR-013**: When translation or voicing does not work, the original MUST be at full volume within 2 s and a mark MUST be shown, with one notice per outage. Voicing resumes by itself with new phrases. (П-34)
- **FR-014**: A failure of voicing MUST NOT stop or damage the recording, the subtitles or the call. (ПН-05)
- **FR-015**: Phrases MUST be voiced in the order they were said. When the voice is more than 8 s behind the end of the phrase, speech is sped up, to at most 1.3 times; when it is more than 15 s behind, the oldest waiting phrases are skipped with a mark. Skipped phrases stay in the subtitles. (П-35)
- **FR-016**: While a translation sounds, the system MUST show it. (brief, risks)

**Voice, address, consent**

- **FR-017**: The user MUST be able to choose a voice for each language from the ready-made voices of the service, and hear a sample. The first choice is a neutral voice. No voice is made from a real person's speech. (П-33)
- **FR-018**: Voicing MUST have its own address, key and model, separate from recognition and translation, with a check button. Keys are stored as the other keys are. (П-08)
- **FR-019**: The rules of 2a for own and cloud addresses MUST apply to voicing: consent before the first sending to a cloud address, the place the text goes to is visible, and no automatic switch from an own server to a cloud one. (П-12, ПН-04)
- **FR-020**: Only the translated text MUST be sent for voicing, never the call's sound.
- **FR-021**: Logs MUST NOT contain phrases, voiced sound or keys; delays, counts and error kinds are allowed. Voiced sound MUST NOT be kept after it has been played. (ПН-04)
- **FR-022**: For a paid service with a known price, the system SHOULD show the approximate cost of voicing a call. (ПН-06)

### Key Entities

- **Voiced phrase**: a translated phrase of the other party with its place in the order and its state: waiting, sounding, voiced, skipped or failed. It exists only during the call.
- **Voicing settings**: the switch, output device, volume of the original, address, key and model.
- **Voice choice**: one ready-made voice per language.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: For 9 phrases of 10, the translation starts to sound within 4 s after the end of the phrase. (ПН-02)
- **SC-002**: In 60 minutes of continuous speech, the average lag of the last 10 minutes is at most 1 s above that of the first 10. (ПН-02, П-35)
- **SC-003**: In 10 minutes of voiced conversation, no voiced phrase is found in the subtitles, the transcript or the recorded system track, on Windows 11 and on Windows 10 with a second device. (П-31)
- **SC-004**: After the network is cut, the other party is heard at full volume within 2 s, in 10 tries of 10. (П-34)
- **SC-005**: On the same test recording, the share of wrongly recognised words with the original lowered is at most 1 percentage point above that without lowering. (П-32)
- **SC-006**: The recording and transcript are complete after each forced failure of voicing. (ПН-05)
- **SC-007**: The owner takes part in a real 30-minute call in headphones, follows it by ear, and no loop occurs.

**Where each is checked**: SC-004 and SC-006 by automatic tests with a stand-in service, and SC-004 also on the owner's PC; SC-001, SC-002, SC-003 and SC-005 on the owner's PC with test recordings, outside CI; SC-007 by the owner. The thresholds of SC-001 and SC-004 were proposed in the brief. Those of SC-002 and SC-005 and the numbers in FR-005 and FR-015 are proposals of this spec, to be confirmed after the trials.

## Assumptions

- Only the user of Voicen hears the voice; the others on the call notice nothing.
- The language pairs are those of 2a: Russian with Spanish and Russian with English.
- The user wears headphones. Voicen reminds but cannot prove it.
- One neutral voice speaks for everyone on the other side; telling people apart by voice may come after 1c.
- The owner's server comes first; a cloud service is another address with consent.
- The neutral Russian voice is chosen by ear during trial 1. The licence of any speech model on the server is checked by whoever runs the server; Voicen ships no such model.
- Voice cloning and a virtual audio cable stay excluded. On Windows 10 the second output device is one the user already has; Voicen installs none.
