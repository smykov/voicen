# Feature Specification: Call Mode 3b — The Others Hear Me in Their Language

**Feature Branch**: `012-call-translated-microphone` (spec directory; work happens on `main` per project rules)

**Created**: 2026-12-24

**Status**: Draft, clarified; not reviewed; trials 1–2 come before planning

**Input**: `/speckit-specify` was started with "3b". Read as the second spec of stage 3 of the call-translation plan: "3b: my translated voice goes into a virtual microphone, so the others on the call hear me in their language." The owner's command is the explicit word that `docs/plan.md` requires before a 3b spec starts.

**Source requirements**: `docs/briefs/call-translation/perevod-analiz-i-trebovaniya.md` П-40…П-47, П-08 and П-12 (voicing address and consent), ПН-02, ПН-04, ПН-05, and the owner's decisions in its section 0. In `docs/requirements.md` v7 this touches FR-39, FR-41, FR-67, NFR-04, NFR-08, the no-go "a virtual audio cable" (§3, ADR-002) and decisions #484. The brief's requirements get FR/NFR numbers in `docs/requirements.md` before planning.

**Prerequisites**:

- Spec 009 (2a) translates my phrases into the other party's language (009 FR-003). 3b voices that translation.
- Spec 011 (3a) works on the owner's PC. 3b uses its voicing address, key, model, consent and the outage rules (011 FR-017 to FR-019, FR-023).
- The owner has decided after 3a trial 1 that the delay is tolerable for the others on a call (brief §6, stop point).
- The owner's server returns speech in Spanish and English; that change is made outside this repository.

**Trials**, two, before planning. Results are written to `research.md` here.

1. **The virtual microphone in two call programs**: on the owner's PC, with a virtual audio cable installed, the cable is chosen as the microphone in two different call programs (for example a desktop messenger and a browser meeting). Voicen plays (a) my own voice passed through and (b) a voiced translation into it. It passes if a second person hears both clearly in both programs, without per-program settings other than choosing the microphone. Each program's noise suppression, echo cancellation and automatic gain are written down, together with whether they cut or distort the voiced speech, and the delay my own voice gets on its way through Voicen.
2. **Delay of my translation**: the chain of 3a trial 1 in the other direction, Russian into Spanish and into English, on a 10-minute recording of my speech. It reports the median, the 90th percentile and the maximum from the end of my phrase to the start of its voice, and the owner judges by ear whether the others can wait that long.

**Stop point**: if trial 1 fails in either program, or the owner finds the delay of trial 2 intolerable, planning stops. The owner then chooses between speeding up the chain, another service, and staying with 3a and subtitles.

**Not in 3b**: a voice made from a voiceprint (3c); streaming "voice to voice" services; a virtual audio driver written or signed by Voicen; capturing one chosen program; translating for more than one language of the others at the same time.

## Clarifications

### Session 2026-12-24

- Q: Are the no-gos "a virtual audio cable" and "spoken simultaneous translation" lifted for 3b (FR-001)? → A: for 3b only; both stay for 1a–1d, and voice cloning stays excluded. (decisions #520)
- Q: What do the others hear while I speak and the translation is not ready (FR-008)? → A: silence, with a "being prepared" mark in the indicator. (#521)
- Q: How is the virtual cable installed (FR-014)? → A: Voicen detects it and links to its maker; it ships and downloads nothing. (#522)

## User Scenarios & Testing *(mandatory)*

### User Story 1 - The others hear me in their language (Priority: P1)

On a call with Spanish speakers the user turns on "Translate my voice". Each Russian phrase they say reaches the others in Spanish through the call program's microphone, whatever the program is.

**Why this priority**: it is the reason for the stage.

**Independent Test**: with the cable chosen as the microphone in a call program, say Russian phrases with the switch on; a second person on the call hears each one in Spanish, in order.

**Acceptance Scenarios**:

1. **Given** the other party's language is Spanish, the cable is the call program's microphone and the switch is on, **When** I finish a Russian phrase, **Then** its Spanish translation reaches the others through the cable.
2. **Given** the switch is on, **When** I speak, **Then** the others hear silence until the translation sounds, and the indicator shows that it is being prepared (FR-008).
3. **Given** subtitles are on, **Then** the voiced words are the same translation as the one shown under my phrase.
4. **Given** the same settings, **When** I use a second, different call program, **Then** it works the same, with nothing changed in Voicen.

---

### User Story 2 - The others always hear me (Priority: P1)

If translation is off, fails or is too slow, the others hear my own voice, as if Voicen were not there.

**Why this priority**: the cable replaces the real microphone in the call program; a failure that leaves silence cuts me out of the call.

**Independent Test**: cut the network in the middle of a phrase and between phrases, and time how soon the others hear my own voice.

**Acceptance Scenarios**:

1. **Given** the switch is off and Voicen is running, **When** I speak, **Then** the others hear my own voice through the cable.
2. **Given** the switch is on, **When** the service stops answering, **Then** within 2 s the others hear my own voice, and the indicator shows a mark.
3. **Given** the service answers again, **Then** translation resumes with my next phrase, and missed phrases are not read out later.
4. **Given** translation fails, **Then** the recording, the subtitles and the call go on.
5. **Given** the cable is the call program's microphone, **When** Voicen is closed or crashes, **Then** the others hear silence; the user was told so when they set the cable up, and Voicen says so again when it is closed during a call with the cable in use.

---

### User Story 3 - I can speak without translation at once (Priority: P1)

The user presses a hotkey and the others hear their own voice, for example to say a name or to talk to a colleague who speaks Russian.

**Why this priority**: the user must keep control over what the others hear.

**Independent Test**: press the hotkey during a phrase and between phrases; the others hear the original.

**Acceptance Scenarios**:

1. **Given** the switch is on, **When** I press the "speak without translation" hotkey, **Then** the others hear my own voice from that moment, and the indicator shows it.
2. **Given** I pressed it during a phrase, **Then** that phrase is not voiced afterwards.
3. **Given** I press it again, **Then** translation returns from my next phrase.

---

### User Story 4 - I see what the others hear (Priority: P1)

During the call the user sees without opening settings whether the others hear the translation, my own voice or silence, and how far the translation is behind.

**Why this priority**: the user speaks to people who cannot tell them that they hear nothing.

**Independent Test**: go through each state (translation, own voice, silence, failure) and check the indicator.

**Acceptance Scenarios**:

1. **Given** a translation is sounding into the cable, **Then** the indicator shows "translation" and the lag.
2. **Given** my own voice goes through, **Then** it shows "own voice"; when nothing goes through, "silence".
3. **Given** translation has failed, **Then** it shows the failure until translation works again.

---

### User Story 5 - Set up once, warn the others (Priority: P2)

The user installs the virtual cable once, picks the voice, checks the result before a call and can tell the others that a translator speaks for them.

**Why this priority**: the first call needs it once; later calls start without it.

**Independent Test**: on a PC without the cable, go from the switch to a working check phrase.

**Acceptance Scenarios**:

1. **Given** no virtual cable is found, **When** I turn the switch on, **Then** the switch stays off and leads to instructions for installing one; the rest of Voicen works.
2. **Given** a cable is found, **Then** the settings name the device that Voicen plays into and the one to choose as the microphone in the call program.
3. **Given** I turn translation on for the first time, **Then** I am reminded to tell the others, and a ready phrase in the other party's language says that I speak through an automatic translator.
4. **Given** no call is running, **When** I start the check and say a phrase, **Then** within 10 s I hear what the others would get.
5. **Given** I choose a male or a female neutral voice, **Then** it is used from the next call.

### Edge Cases

- The other party's language is "auto" and none of their phrases has a known language yet: there is no target, so my own voice goes through and the indicator says why (009 FR-003).
- My phrase is already in the other party's language: it is not translated (009 FR-004); my own voice goes through for it.
- Loudspeakers: my microphone picks up the others and the voice of 3a. That speech can be recognised as mine and translated back to them. The warning of 011 FR-007 is extended to say so, and translation starts only if I go on (FR-011).
- I speak while my previous translation is still sounding: the new phrase waits its turn; the lag rules of FR-010 apply.
- The others speak while my translation sounds: it plays to its end; the user decides whether to stop it with the hotkey.
- The chosen microphone disappears: the others hear silence, the indicator shows it, and Voicen does not switch to another microphone by itself.
- The cable is removed during a call: translation stops with a notice; the call program loses its microphone, which Voicen cannot change.
- The call program's noise suppression cuts the voice: trial 1 names the programs and settings where it happens; the instructions say what to change there.
- Dictation is used during a call with translation on: the dictated text is not sent to the others, and while I dictate my own voice does not go through either.
- Two phrases in a row in different languages: each is handled as in 2a.

## Requirements *(mandatory)*

### Functional Requirements

**Translation into the microphone**

- **FR-001**: The system MUST offer a "Translate my voice" switch, off by default. With it on, the translation of my phrases into the other party's language is voiced into the virtual cable. (П-40) This is spoken translation of the user's own voice into a virtual audio cable; the owner lifted both no-gos of `docs/requirements.md` §3 for 3b only (decisions #520). If a cable, an address, a consent or a target language is missing, the switch stays off and leads to the missing setting.
- **FR-002**: A voiced phrase MUST be the same translation that 2a produced for my phrase; it is not translated a second time. Translation of my phrases is turned on for this, whatever the display mode of 009 FR-006.
- **FR-003**: The target language MUST be the one of 009 FR-003. Without a known target my own voice goes through.
- **FR-004**: The voice MUST go only into the cable's playback device that the user chose. It MUST NOT be heard in my headphones unless the check of FR-016 is running, and MUST NOT get into the recorded tracks, recognition or the subtitles.
- **FR-005**: The voice MUST be a neutral ready-made voice of the service, male or female on the user's choice, kept per language of the others; the choice applies from the next call. (П-44) No voice is made from a real person's speech (3c).

**My own voice**

- **FR-006**: While Voicen runs and the cable is set up, my own voice from the microphone chosen in Voicen MUST go into the cable whenever no translation is sent: with the switch off, during an outage, for a phrase that is not translated, and while the hotkey of FR-007 is active. (П-42) The delay that Voicen adds to my own voice is measured in trial 1; the proposal is at most 150 ms.
- **FR-007**: The system MUST offer a "speak without translation" hotkey that switches between translation and my own voice at once. (П-43) A phrase I start or finish while my own voice goes through is not voiced afterwards.
- **FR-008**: While I speak with translation on, the others MUST hear silence until the translation sounds; the indicator shows that a translation is being prepared. (decisions #521)
- **FR-009**: Within 2 s after translation fails, my own voice MUST go through; a phrase whose sound has fully arrived is played to its end first. One notice per outage. Translation resumes by itself with my next phrase, and missed phrases are not voiced later. (П-42, 011 FR-013, FR-023)

**Lag**

- **FR-010**: My phrases MUST be voiced in the order I said them. The lag rules of 011 FR-015 apply: speed-up, then skipping the oldest waiting phrases. For a skipped phrase my own voice does not go through afterwards; it is marked in the subtitles. The thresholds are set again after trial 2.

**Safety and the others**

- **FR-011**: When the output is not known to be headphones, the warning of 011 FR-007 MUST also say that what the microphone picks up can be translated and sent to the others. Translation starts only after the user goes on.
- **FR-012**: When translation is turned on for the first time, the system MUST remind the user to tell the others and offer a ready phrase in the other party's language: "I am speaking through an automatic translator", in Spanish and in English. It can be voiced into the cable or copied. (П-46)
- **FR-013**: The indicator of call mode MUST show, without opening settings, what the others hear (translation, own voice or silence) and the current lag. (П-45)

**Setup**

- **FR-014**: The ordinary install of Voicen MUST NOT need administrator rights, and everything else MUST work without a cable. (П-41) The cable is installed separately, on the user's choice: Voicen only detects a cable and, when none is found, gives instructions with a link to its maker's site; Voicen ships and downloads no cable. (decisions #522) The instructions name VB-CABLE's author.
- **FR-015**: The settings MUST name the cable's device that Voicen plays into and the device to choose as the microphone in the call program. They warn once that with the cable chosen in a call program the others hear silence while Voicen is not running.
- **FR-016**: The settings MUST offer a check without a call: I say a phrase and within 10 s hear in my headphones what the others would get. It sends the phrase as a call would, with the same consent. (П-47)
- **FR-017**: Text for voicing MUST follow the rules of 011 FR-018, FR-019 and FR-021: own or cloud address, consent before the first sending to a cloud host, nothing switched to a cloud address by itself, nothing private in the logs, no voiced sound kept after it has been played. Only text is sent for voicing, never my sound.
- **FR-018**: A failure of translation, voicing or the cable MUST NOT stop or damage the recording, the subtitles or the call. (ПН-05) Turning the switch on or off MUST NOT leave a gap in the recorded microphone track or change its timing.

### Key Entities

- **Outgoing phrase**: a phrase of mine with its translation, its place in the order and its state: waiting, sounding, voiced, skipped, failed or passed through as my own voice. It exists only during the call.
- **Microphone route**: what goes into the cable at a moment (translation, own voice, silence) and why.
- **Outgoing settings**: the switch, the cable's devices, the voice per language of the others, the hotkey.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: In two different call programs a second person hears my translated phrases and my own voice clearly, with only the microphone chosen in each program. (П-40)
- **SC-002**: For 9 phrases of 10 that do not wait behind another, my translation starts sounding for the others within the limit set after trial 2, at most the 8 s of 3a (011 SC-001).
- **SC-003**: The network is cut during a phrase and between phrases: in 10 tries of 10 each, my own voice reaches the others within 2 s after the voice stops, and the indicator shows the mark. (П-42)
- **SC-004**: After the hotkey, the others hear my own voice within 0.5 s, in 10 tries of 10. (П-43)
- **SC-005**: The indicator shows the right state in every state of User Story 4, in 10 tries of 10.
- **SC-006**: A user on a PC without a cable goes from the switch to a working check phrase following only Voicen's instructions; the ordinary install of Voicen asks for no administrator rights. (П-41, П-47)
- **SC-007**: In 60 minutes of my continuous speech the lag does not grow, by the measure of 011 SC-002. (ПН-02)
- **SC-008**: The recording and transcript are complete after each forced failure of translation or of the cable. (ПН-05)
- **SC-009**: The owner takes part in a real 30-minute call with Spanish or English speakers, and the others confirm that they understood the translation.

**Where each is checked**:

- Automatic tests with a stand-in service and a stand-in cable: order, routing between translation, own voice and silence, the hotkey, failures, consent, nothing private in the log, nothing kept on disk (FR-002 to FR-004, FR-006, FR-007, FR-009, FR-010, FR-017), SC-003 to SC-005 and SC-008.
- Interface tests: the switch, the settings, the warnings, the ready phrase, the indicator (FR-001, FR-011 to FR-016).
- The owner's PC with test recordings and two call programs, outside CI: FR-004 to FR-006, FR-014, FR-018, SC-001, SC-002, SC-006, SC-007.
- The owner and the others on the call: SC-009.

The 2 s of SC-003 and the 10 s of FR-016 come from the brief. The other numbers are proposals of this spec, to be confirmed after the trials.

## Assumptions

- Only one language of the others per call, the target of 009 FR-003.
- The virtual cable is one the user installs; Voicen writes and signs no audio driver. Any cable that offers a playback device and a matching microphone works; VB-CABLE is the one named in the instructions.
- The call program uses the cable as its microphone; Voicen does not change the settings of other programs.
- With the cable in the call program, Voicen must be running for the others to hear me. This is the cost of the design and is told to the user.
- The microphone track recorded by call mode stays my real microphone, not what went into the cable.
- The user usually wears headphones. Loudspeakers are allowed after the warning of FR-011.
- The server's speech model licence is checked by whoever runs the server; Voicen ships no such model.
- Voice cloning stays excluded (3c). The no-gos lifted for 3b (decisions #520) are written into `docs/requirements.md` §3 together with the FR/NFR numbers, before planning.
