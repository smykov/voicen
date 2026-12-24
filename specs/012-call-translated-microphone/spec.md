# Feature Specification: Call Mode 3b — The Others Hear Me in Their Language

**Feature Branch**: `012-call-translated-microphone` (spec directory; work happens on `main` per project rules)

**Created**: 2026-12-24

**Status**: Draft, clarified (2 sessions), roast round 1 answered (`reviews/1.md`); trials 1–2 come before planning

**Input**: `/speckit-specify` was started with "3b". Read as the second spec of stage 3 of the call-translation plan: "3b: my translated voice goes into a virtual microphone, so the others on the call hear me in their language." The owner's command is the explicit word that `docs/plan.md` requires before a 3b spec starts.

**Source requirements**: `docs/briefs/call-translation/perevod-analiz-i-trebovaniya.md` П-40…П-47, П-08 and П-12 (voicing address and consent), ПН-02, ПН-04, ПН-05, and the owner's decisions in its section 0. In `docs/requirements.md` v7 this touches FR-05, FR-10, FR-19, FR-30, FR-34, FR-35, FR-36, FR-39, FR-40, FR-41, FR-42, FR-67, NFR-02, NFR-04, NFR-08, NFR-09, and the no-go "a virtual audio cable" (§3, ADR-002). Decisions: #484 (its "virtual audio cable stays excluded" part is replaced for 3b by #520), #493, #494 (narrowed by #526), #520–#529. The brief's requirements get FR/NFR numbers in `docs/requirements.md` before planning.

**Prerequisites**:

- Spec 009 (2a) translates my phrases into the other party's language (009 FR-003). 3b voices that translation.
- Spec 011 (3a) works on the owner's PC. 3b uses its voicing address, key, model, consent and failure rules (011 FR-017 to FR-019, FR-023). 3b does not wait for 3a's Windows 10 part (#492): its voice goes to the cable, not to the default output, so it needs no capture exclusion; on Windows 10 it is best-effort (req NFR-08).
- The owner's server returns speech in Spanish and English; that change is made outside this repository.

**Trials**, two, before planning. Results are written to `research.md` here.

1. **The virtual microphone in two call programs**: on the owner's PC, with a virtual audio cable installed, the cable is chosen as the microphone in two different call programs (for example a desktop messenger and a browser meeting). Voicen plays (a) my own voice passed through and (b) a voiced translation into it. It passes if, in each program, a second person repeats correctly at least 9 of 10 test phrases of each kind, with no per-program setting other than choosing the microphone, and my own voice is delayed by Voicen by at most 150 ms (proposal). It also writes down, per program:
   - noise suppression, echo cancellation and automatic gain, and whether they cut or distort the voiced speech, the first syllable included;
   - what the program does after 5 minutes of digital silence on the cable (a "microphone not working" warning, an automatic mute);
   - whether the loop of FR-005b shows up when the Windows default input is set to the cable;
   - whether the microphone can be used by the call track, dictation and the cable route together.
2. **Delay of my translation**: the chain of 3a trial 1 in the other direction, Russian into Spanish and into English, on a 10-minute recording of my speech, with 2a and 3a on for both sides and all requests on the same server. It reports the median, the 90th percentile and the maximum from the start and from the end of my phrase to the start of its voice, once with today's 10 s phrase cut and once with a 5 s cut (proposal). The owner judges by ear whether the others can wait that long and chooses the cut (#529).

**Stop point**: planning stops if trial 1 fails in both programs, or the owner finds the delay of trial 2 intolerable with either cut. The owner then chooses between speeding up the chain, another service, and staying with 3a and subtitles. If only one program fails, or only the first syllables are cut, the owner decides whether 3b goes on with the programs that passed, and the instructions name the ones that failed.

**Not in 3b**: a voice made from a voiceprint (3c); streaming "voice to voice" services; a virtual audio driver written or signed by Voicen; capturing one chosen program; translating for more than one language of the others at the same time; a hold mode for the hotkey (could come later).

## Clarifications

### Session 2026-12-24

- Q: Are the no-gos "a virtual audio cable" and "spoken simultaneous translation" lifted for 3b (FR-001)? → A: for 3b only; both stay for 1a–1d, and voice cloning stays excluded. (decisions #520)
- Q: What do the others hear while I speak and the translation is not ready (FR-008)? → A: silence, with a "being prepared" mark. (#521)
- Q: How is the virtual cable installed (FR-014)? → A: Voicen detects it and links to its maker; it ships and downloads nothing. (#522)

### Session 2026-12-24 (after roast round 1)

- Q: What do the others get for a phrase that was said in silence and is then not voiced? → A: a phrase already in their language is played as my recorded voice in its place; the others are lost, and I see "not heard by the others" for 5 s (FR-008a). (#523)
- Q: What goes into the cable between my phrases with the switch on? → A: silence (FR-005a). (#524)
- Q: Does my own voice go into the cable while call mode is off? → A: no; only in call mode, NFR-02 stays (FR-006). (#525)
- Q: Loudspeakers while 3a also voices the others? → A: 3b alone after the warning; with 3a on, headphones confirmed once per device (FR-011). (#526)
- Q: The microphone is lost during a call? → A: the recording follows FR-42; the cable gets silence and a notice until I confirm the new microphone, never a cable device (FR-006a). (#527)
- Q: The notice to the others: once or at every call? → A: at every call start with the switch on, 10 s, can be turned off, buttons to voice it (FR-012). (#528)
- Q: Cut my phrases shorter? → A: trial 2 measures a 10 s and a 5 s cut; the owner chooses (Trials). (#529)
- The other roast findings (outage rule, loops, dictation, indicator place, check, cable detection, hotkey, clocks, log, criteria) were answered from existing sources; see `reviews/1.md` and the FRs they name.

### Session 2026-12-24 (clarify, after roast round 1)

- Q: Is the outage shared by 3a and 3b? → A: no; each direction counts its own failures, and an outage of one does not switch the other (FR-009). (#530)
- Q: Is the switch remembered between calls and restarts? → A: yes, it stays as last set; the call-start reminder of FR-012 shows it is on (FR-001). (#531)
- Q: Is the "speak without translation" hotkey state kept for the next call and after the switch goes off and on? → A: yes, it stays as last set; the indicator shows "own voice (hotkey)" from the call start (FR-007). (#532)

## User Scenarios & Testing *(mandatory)*

### User Story 1 - The others hear me in their language (Priority: P1)

On a call with Spanish speakers the user turns on "Translate my voice". Each Russian phrase they say reaches the others in Spanish through the call program's microphone, whatever the program is.

**Why this priority**: it is the reason for the stage.

**Independent Test**: with call mode on, Subtitles on and the cable chosen as the microphone in a call program, say Russian phrases with the switch on; a second person on the call hears each one in Spanish, in order.

**Acceptance Scenarios**:

1. **Given** the other party's language is Spanish, the cable is the call program's microphone and the switch is on, **When** I finish a Russian phrase, **Then** its Spanish translation reaches the others through the cable.
2. **Given** the switch is on, **When** I speak, **Then** the others hear silence until the translation sounds, and the subtitle window shows that it is being prepared (FR-008).
3. **Given** subtitles are on, **Then** the voiced words are the same translation as the one shown under my phrase.
4. **Given** the same settings, **When** I use a second, different call program, **Then** it works the same, with nothing changed in Voicen.

---

### User Story 2 - The others hear me when translation cannot (Priority: P1)

If translation is off or out of service, the others hear my own voice, as if Voicen were not there. If a single phrase cannot be voiced, I see it at once and can repeat it.

**Why this priority**: the cable replaces the real microphone in the call program; a failure that leaves silence cuts me out of the call.

**Independent Test**: cut the network in the middle of a phrase and between phrases, and time how soon the others hear my own voice; make one phrase late and check the mark.

**Acceptance Scenarios**:

1. **Given** call mode is on and the switch is off, **When** I speak, **Then** the others hear my own voice through the cable.
2. **Given** the switch is on, **When** the network is cut, **Then** my own voice reaches the others within the length of the phrase in progress plus 7 s, and live for every later phrase, and the subtitle window shows the outage (FR-009).
3. **Given** the service answers again, **Then** translation resumes with the phrase that starts after it, and phrases missed during the outage are not read out later.
4. **Given** one phrase is late or fails, **Then** the subtitle window shows "not heard by the others" for it for at least 5 s, and nothing is played for it (FR-008a).
5. **Given** translation fails, **Then** the recording, the subtitles and the call go on.
6. **Given** the cable is the call program's microphone, **When** Voicen is closed, crashes or call mode is off, **Then** the others hear silence; the user was told so when they set the cable up, and Voicen says so again when call mode stops or Voicen is closed with the cable in use.

---

### User Story 3 - I can speak without translation at once (Priority: P1)

The user presses a hotkey and the others hear their own voice, for example to say a name or to talk to a colleague who speaks Russian.

**Why this priority**: the user must keep control over what the others hear.

**Independent Test**: press the hotkey during a phrase, during a sounding translation and between phrases; the others hear the original.

**Acceptance Scenarios**:

1. **Given** the switch is on, **When** I press the "speak without translation" hotkey, **Then** the others hear my own voice from that moment, a sounding translation stops, waiting phrases are dropped with a mark, and the subtitle window shows "own voice (hotkey)".
2. **Given** I pressed it during a phrase, **Then** that phrase is not voiced afterwards.
3. **Given** I press it again, **Then** translation returns from my next phrase.

---

### User Story 4 - I see what the others hear (Priority: P1)

During the call the user sees without opening settings whether the others hear the translation, my own voice or silence and why, and how far the translation is behind.

**Why this priority**: the user speaks to people who cannot tell them that they hear nothing.

**Independent Test**: go through each line of the FR-005a order and check what is shown.

**Acceptance Scenarios**:

1. **Given** a translation is sounding into the cable, **Then** the subtitle window shows "translation" and the lag.
2. **Given** my own voice goes through, **Then** it shows "own voice" and the cause (switch off, hotkey, outage, no target); given silence, it shows "silence" and the cause (I speak, dictation, microphone lost, between phrases).
3. **Given** translation is in an outage, **Then** it shows the outage until translation works again.
4. **Given** Record is on, **Then** the recording indicator shows the same state in short form.

---

### User Story 5 - Set up once, warn the others (Priority: P2)

The user installs the virtual cable once, picks the voice, checks the result before a call and tells the others that a translator speaks for them.

**Why this priority**: the first call needs it once; later calls start without it.

**Independent Test**: on a PC without the cable, go from the switch to a working check phrase.

**Acceptance Scenarios**:

1. **Given** no virtual cable is found, **When** I turn the switch on, **Then** the switch stays off and leads to instructions for installing one; the rest of Voicen works.
2. **Given** a cable is found, **Then** the settings name the device that Voicen plays into and the one to choose as the microphone in the call program.
3. **Given** a call starts with the switch on, **Then** for 10 s I am reminded to tell the others, with buttons that voice "I am speaking through an automatic translator" into the cable in Spanish or English, or copy it (FR-012).
4. **Given** no call is running, **When** I start the check, pick a target language and say a phrase, **Then** within 10 s after its end I hear its translation in the Windows default output, and then my recorded voice as the others would hear it.
5. **Given** I choose a voice for a language of the others, **Then** it is used from the next call.

### Edge Cases

- The other party's language is "auto" and none of their phrases has a known language yet: there is no target, so my own voice goes through live and the subtitle window says why (009 FR-003). This is known before the phrase starts.
- My phrase is already in the other party's language: it is not translated (009 FR-004) and is played into the cable as my recorded voice in its place (FR-008a). With a fixed language for my side every phrase counts as being in it (009 FR-005a), so this is detected only with "auto" for my side; the settings recommend "auto" for my side when I mix languages. A translation equal to its original is handled the same way.
- Loudspeakers: my microphone picks up the others and the voice of 3a. That speech can be recognised as mine and translated back to them. FR-011 applies.
- A call starts with the "speak without translation" hotkey still active from an earlier call: the others hear my own voice from the first moment; the indicator and the reminder say so, and one press returns to translation (FR-007, #532).
- 3a is in an outage while 3b works, or the reverse: each direction keeps its own state; the subtitle window shows each outage on its own (FR-009, #530).
- I speak while my previous translation is still sounding: the new phrase waits its turn; the lag rules of FR-010 apply.
- The others speak while my translation sounds: it plays to its end; the user decides whether to stop it with the hotkey.
- The chosen microphone disappears: the recording follows req FR-42; the cable gets silence and a notice until the user confirms the new microphone (FR-006a).
- The microphone or the Windows default output becomes a cable device during the call: the cable route stops with a notice, the recording goes on (FR-005b).
- The cable is removed during a call: translation stops with a notice; the call program loses its microphone, which Voicen cannot change.
- The call program's noise suppression cuts the voice: trial 1 names the programs and settings where it happens; the instructions say what to change there.
- Dictation during a call with the switch on or off: nothing from my microphone goes into the cable while I dictate, and no phrase overlapping the dictation is voiced (FR-008b).
- Two phrases in a row in different languages: each is handled as in 2a.
- Two cables, or a cable of another maker: the user picks one (FR-015).

## Requirements *(mandatory)*

### Functional Requirements

**Translation into the microphone**

- **FR-001**: The system MUST offer a "Translate my voice" switch, off by default. With it on, the translation of my phrases into the other party's language is voiced into the virtual cable. (П-40) This is spoken translation of the user's own voice into a virtual audio cable; the owner lifted both no-gos of `docs/requirements.md` §3 for 3b only (decisions #520). If call mode with Subtitles, a cable, an address, a consent or a target language setting is missing, the switch stays off and leads to the missing setting. Turning Subtitles off turns the switch off (as #493). The switch is kept as last set across calls and restarts; a switch kept on while a setting has since gone missing stays off and leads to that setting. (#531)
- **FR-002**: A voiced phrase MUST be the same translation that 2a produced for my phrase; it is not translated a second time. 3b asks for the translation of my phrases without showing it, whatever the display mode of 009 FR-006 (009 FR-006 is amended to allow this, as it does for 3a).
- **FR-003**: The target language MUST be the one of 009 FR-003. Without a known target my own voice goes through live.
- **FR-004**: The voice MUST go only into the cable's playback device that the user chose. It MUST NOT be heard in my headphones unless the check of FR-016 is running, and MUST NOT get into the recorded tracks, recognition or the subtitles.
- **FR-005**: The voice for each language of the others MUST be chosen as in 011 FR-017 (from the list the service gives, or by name), from the next call; it is a neutral ready-made voice of the service. For the owner's server the settings offer a "male" and a "female" voice, named by ear in trial 2. (П-44) No voice is made from a real person's speech (3c).

**What goes into the cable**

- **FR-005a**: At any moment the cable MUST carry exactly one source, by this order: (1) Voicen not running, or call mode off → nothing (FR-006); (2) dictation, the dictation guard of FR-008b, or a lost microphone (FR-006a) → silence; (3) the switch off, the hotkey of FR-007 active, an outage (FR-009), or no known target (FR-003) → my own voice, live; (4) a translation or my recorded voice (FR-008a) sounding → that sound; (5) otherwise, whether I speak or not → silence (#521, #524). Own voice and translation are never mixed. Each change of source is logged (FR-019).
- **FR-005b**: Voicen MUST NOT read its microphone from a cable's recording device and MUST NOT play into a device that call mode captures. Both hold during the whole call: if the microphone or the Windows default output becomes a cable device (by choice, by a default change or by the req FR-42 fallback), the cable route stops before the capture opens it, with a notice, and the recording goes on.

**My own voice**

- **FR-006**: While call mode is on (req FR-30) and the cable is set up, my own voice from the microphone of the call track MUST go into the cable in the cases of FR-005a (3). (П-42) Outside call mode Voicen does not open the microphone for the cable (req NFR-02), and the cable carries nothing; the settings say so (FR-015). (#525) The delay that Voicen adds to my own voice is at most the value set in trial 1 (proposal 150 ms).
- **FR-006a**: When the microphone is lost during a call, the recorded track follows req FR-42; the cable gets silence and a notice in the subtitle window until the user confirms the new microphone there; a cable's recording device is never taken (FR-005b). (#527)
- **FR-007**: The system MUST offer a "speak without translation" hotkey: a toggle, active only while the switch is on in call mode, with no default key, registered and its conflicts reported as in req FR-05, and the press not delivered to the focused program (req FR-10). (П-43) Pressing it switches to my own voice at once, stops a sounding translation and drops the waiting ones, which are marked in the subtitles; a phrase I start or finish while it is active is not voiced afterwards. While it is active the subtitle window shows "own voice (hotkey)". Its state is kept as last set, across calls, restarts and the switch going off and on: a call that starts with it active sends my own voice from the first moment, and the indicator and the call-start reminder (FR-012) show it. (#532)
- **FR-008**: While I speak with translation on, the others MUST hear silence until the translation sounds; the subtitle window shows that a translation is being prepared. (decisions #521)
- **FR-008a**: A phrase said in silence that is then not voiced (late by 009 FR-010, failed, skipped by FR-010, cut by the hotkey) MUST be shown as "not heard by the others" in the subtitle window for at least 5 s (proposal), and marked in the subtitles; nothing is played for it. A phrase found to be already in the other party's language, or whose translation equals its original, MUST be played into the cable as my recorded voice, in its place in the order and under the lag rules of FR-010. Live own voice is used only in the cases of FR-005a (3), which are known before a phrase starts. (#523)
- **FR-008b**: From a dictation's start to 0.5 s after its end (proposal), nothing from my microphone MUST go into the cable, and no phrase overlapping that time is voiced or played; such phrases stay in the subtitles and the transcript (req FR-36). The subtitle window shows "silence: dictation". A translation already sounding is played to its end.
- **FR-009**: A phrase has failed when its translation is late (009 FR-010) or its voice has not started arriving 5 s after it was sent (011 FR-023). Three failures in a row of my phrases, or a refused key on one of them, are an outage of 3b. It is counted apart from 3a's (011 FR-013): an outage of 3a does not switch 3b to my own voice, and an outage of 3b does not stop the voicing of the others. (#530) During an outage my own voice goes through live (FR-005a (3)); my phrases are still sent, their answers are not played, and the first success ends the outage; translation resumes with the phrase that starts after it, and phrases missed are not voiced later. A phrase whose sound has fully arrived is played to its end first. One notice per outage. (П-42, 011 FR-013, FR-023)

**Lag**

- **FR-010**: My phrases MUST be voiced in the order I said them. The lag rules of 011 FR-015 apply, with the lag measured from the end of the phrase: speed-up, then skipping the oldest waiting phrases. A skipped phrase is handled by FR-008a. The thresholds and the phrase cut are set again after trial 2 (#529).

**Safety and the others**

- **FR-011**: When the output is not known to be headphones, the warning of 011 FR-007 MUST also say that what the microphone picks up can be translated and sent to the others. With 3a off, translation starts after the user goes on. With 3a on as well, 3b starts only after the user confirms once per output device that it is headphones. (#526)
- **FR-012**: At each call start with the switch on, the system MUST show for 10 s a reminder to tell the others, which can be turned off as the recording reminder of req FR-35, with buttons that voice the ready phrase "I am speaking through an automatic translator" into the cable in Spanish or in English, or copy it. The phrase is voiced only between my phrases. The reminder also says whether the "speak without translation" hotkey is active (FR-007). (П-46, #528, #532)
- **FR-013**: The subtitle window MUST show, without opening settings, what the others hear by the FR-005a order with its cause, and the lag of 011 FR-015; while Record is on the recording indicator shows the same in short form. A change shows within 0.5 s (proposal). (П-45)

**Setup**

- **FR-014**: The ordinary install of Voicen MUST NOT need administrator rights (req NFR-09), and everything else MUST work without a cable. (П-41) The cable is installed separately, on the user's choice: Voicen only detects a cable and, when none is found, gives instructions with a link to its maker's site; Voicen ships and downloads no cable. (#522) The instructions name VB-CABLE as donationware by VB-Audio, point to its single free cable, and say that the cable's own installer may ask for administrator rights.
- **FR-015**: Voicen MUST list the playback devices whose name matches a known cable (VB-CABLE first) and let the user pick another playback device, with a warning; the matching recording device is the one with the same cable name. The settings name the device Voicen plays into and the device to choose as the microphone in the call program, and warn once that the others hear silence while Voicen is not running or call mode is off.
- **FR-016**: The settings MUST offer a check without a call: it asks for a target language (Spanish or English, the last used one by default), records one phrase, plays its translation only in the Windows default output, never in the cable, within 10 s after the end of the phrase, and then plays my recorded voice as the others would hear it. It needs no call mode and sends the phrase as a call would, with the same consent. (П-47)
- **FR-017**: Text for voicing MUST follow the rules of 011 FR-018, FR-019 and FR-021: own or cloud address, consent before the first sending to a cloud host, nothing switched to a cloud address by itself, nothing private in the logs, no voiced sound kept after it has been played. Only text is sent for voicing, never my sound. My recorded voice of FR-008a is kept only in memory until played.
- **FR-018**: A failure of translation, voicing or the cable MUST NOT stop or damage the recording, the subtitles or the call. (ПН-05) Turning the switch on or off MUST NOT leave a gap in the recorded microphone track or change its timing.
- **FR-019**: The log MUST hold, without text or sound, each change of what the cable carries with its time and cause, and per phrase: voiced, played as my voice, not heard and why, and the time from the start and from the end of the phrase to the first sound in the cable.

### Key Entities

- **Outgoing phrase**: a phrase of mine with its translation, its place in the order and its state: waiting, sounding, voiced, played as my voice, skipped, failed, cut by the hotkey or by dictation. It exists only during the call.
- **Microphone route**: which source of FR-005a the cable carries at a moment, and why.
- **Outgoing settings**: the switch, the cable's devices, the voice per language of the others, the hotkey and its state, the reminder on or off, the headphones confirmations. The switch and the hotkey state are kept as last set across calls and restarts (FR-001, FR-007).

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: In two different call programs a second person repeats correctly at least 9 of 10 of my translated phrases and 9 of 10 phrases in my own voice, with only the microphone chosen in each program. (П-40)
- **SC-002**: For 9 phrases of 10 that do not wait behind another, my translation starts sounding for the others within the limit set after trial 2, at most the 8 s of 3a (011 SC-001), from the end of the phrase; the lag of every phrase, waiting or not, is at most 15 s plus the length of the phrase being voiced, and at most 10 % are skipped, as in 011 SC-002.
- **SC-003**: The network is cut during a phrase and between phrases: in 10 tries of 10 each, my own voice reaches the others within the length of the phrase in progress plus 7 s (proposal) from the cut, and live for every later phrase until the network returns; the subtitle window shows the outage. (П-42)
- **SC-004**: After the hotkey, the others hear my own voice within 0.5 s, in 10 tries of 10. (П-43)
- **SC-005**: The subtitle window shows the right source and cause for every line of FR-005a, in 10 tries of 10.
- **SC-006**: A user on a clean Windows 11 (Windows Sandbox on the owner's PC, as req NFR-09, or a second PC) goes from the switch to a working check phrase following only Voicen's instructions; the ordinary install of Voicen asks for no administrator rights. (П-41, П-47)
- **SC-007**: In 60 minutes of my continuous speech the lag does not grow, by the measure of 011 SC-002. (ПН-02)
- **SC-008**: The recording and transcript are complete after each forced failure of translation or of the cable. (ПН-05)
- **SC-009**: The owner takes part in a real 30-minute call with Spanish or English speakers, and the others confirm that they understood at least 9 of 10 of my phrases (proposal), counted by the owner afterwards from the transcript.
- **SC-010**: In 60 minutes of pass-through my own voice is delayed by at most the value of trial 1 (proposal 150 ms) at the start and at the end, without audible clicks at a change of source.
- **SC-011**: No phrase that overlaps a dictation reaches the cable, for a dictation inside, across the start of and across the end of a phrase.

**Where each is checked**:

- Automatic tests in core with a stand-in service and a stand-in cable: the FR-005a order, FR-008 silence, FR-008a, FR-008b, the hotkey, the outage rule, order and lag, consent, nothing private in the log, nothing kept on disk, the log of FR-019 (FR-002 to FR-010, FR-017, FR-019), SC-005, SC-008, SC-011, and the logic of SC-003 and SC-004.
- Interface tests: the switch, the settings, the warnings, the reminder, the subtitle window states, the check (FR-001, FR-011 to FR-016).
- The owner's PC with test recordings and two call programs, outside CI, read from the FR-019 log: FR-004 to FR-006, FR-005b, FR-014, FR-018, SC-001 to SC-004, SC-006, SC-007, SC-010.
- The owner and the others on the call: SC-009.

The 2 s outage limit of the brief is replaced by SC-003's measure, since under #521 own voice can only return after the phrase in progress. The 10 s of FR-016 comes from the brief. The other numbers are proposals of this spec, to be confirmed after the trials.

## Assumptions

- Only one language of the others per call, the target of 009 FR-003.
- The virtual cable is one the user installs; Voicen writes and signs no audio driver. Any cable that offers a playback device and a matching recording device works; VB-CABLE is the one named in the instructions. A link to its maker needs none of the brief's bundling conditions.
- The call program uses the cable as its microphone; Voicen does not change the settings of other programs.
- With the cable in the call program, Voicen must be running and call mode on for the others to hear me. This is the cost of the design and is told to the user.
- The microphone track recorded by call mode stays my real microphone, not what went into the cable. The transcript does not record what went into the cable; the FR-019 log does, without text.
- The user usually wears headphones. Loudspeakers are allowed after the warning of FR-011, with the headphones confirmation when 3a is on too.
- The server's speech model licence is checked by whoever runs the server; Voicen ships no such model.
- Voice cloning stays excluded (3c).
- Before planning, these are written together with the FR/NFR numbers: the no-gos lifted by #520 into `docs/requirements.md` §3; one sentence in req FR-42 for the cable route (FR-006a); 009 FR-006 allowing 3b to ask for my translation without showing it; spec 011's edge case "my own phrases are never voiced" corrected for 3b.
