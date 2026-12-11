# DUTH-240: Parley MVP — real-time bilingual captions for any meeting app

## Context and problem

Teams that speak different languages lose time and confidence in meetings. People miss points, do not dare to answer, and leave without the same understanding of who does what.

Meeting platforms now ship built-in translation (Teams Interpreter agent, Google Meet speech translation), but each one:

- works only inside its own platform, while real teams switch between Zoom, Teams, Meet, Slack huddles, Lark and others in a single week;
- is tied to an enterprise plan the individual user does not control;
- covers English and European language pairs first, with weak Vietnamese support and no knowledge of team jargon;
- helps only with listening, not speaking.

Parley is a desktop app that sits beside any meeting app. It captures the meeting audio and the user's microphone on the user's own machine and shows live bilingual captions. It also helps the user reply in the meeting language and writes bilingual notes afterwards. No bot joins the call, and other participants install nothing.

Parley is a commercial product. The first users are individuals, starting with the requester's own team.

## Goals

- G1. Live bilingual captions for any meeting app on macOS, Windows and Linux (Ubuntu).
- G2. Vietnamese ⇄ English quality first. The user picks any output language, and the app never assumes a fixed pair.
- G3. Provider-agnostic: every AI stage (speech-to-text, translation, later text-to-speech) goes through an adapter. Cloud and local providers plug in by configuration, not code changes.
- G4. Help the user speak: turn what the user means, written in their own language, into ready-to-say replies in the meeting language.
- G5. Bilingual meeting notes with action items after the meeting.
- G6. Glossary support so names and team jargon are transcribed and translated consistently.

## Non-goals (MVP)

- Synthesized translated speech sent into the meeting through a virtual microphone (phase 2).
- A mode that guarantees nothing leaves the machine. Local providers are supported through adapters, but the MVP does not certify an offline-only mode.
- Managed provider accounts, billing, user accounts, team or shared glossaries (phase 3).
- Mobile apps, browser extension, meeting-platform bots or SDK integrations.
- Recording or storing raw audio.
- Final product name, trademark and store listings. "Parley" is a codename.

## Users and use cases

**Primary user:** an individual knowledge worker whose meetings run in a language that is not their first, e.g. a Vietnamese engineer in an English-speaking project meeting.

- UC1. **Follow the meeting.** The user starts a session, picks the output language, and reads live captions (original and translation) while the meeting runs in any app.
- UC2. **Catch up.** The user missed a part and asks for a short summary of the last minutes in their own language.
- UC3. **Reply.** The user types what they want to say in their own language and gets 2–3 natural replies in the meeting language to read out.
- UC4. **Keep terms right.** The user adds project names, people and jargon to a glossary once, and later sessions spell and translate them correctly.
- UC5. **Afterwards.** The user gets bilingual notes with decisions and action items and exports them as Markdown.
- UC6. **Bring your own provider.** The user configures an STT provider and a translation provider with their own API keys, or points to a local server.

## Acceptance criteria

Reference setup for every latency criterion (AC2, AC9, AC10, AC11): a wired or Wi-Fi connection of at least 50 Mbps down / 10 Mbps up, the reference cloud providers chosen at the plan step, and one of these machines per OS:

| OS | Reference machine |
|---|---|
| macOS 13+ | Apple M1, 8 GB RAM |
| Windows 11 | 4-core x86-64 CPU from 2020 or later (Intel Core i5-1135G7 or AMD Ryzen 5 5500U class), 8 GB RAM |
| Ubuntu 22.04/24.04 | same x86-64 class as Windows, 8 GB RAM |

Latency targets must hold on every OS in the table. Measurements are recorded in the repo with the machine, OS version and providers used.

Capture and captions
- AC1. Given a meeting running in any app on macOS 13+, Windows 10/11 or Ubuntu 22.04+/24.04 (X11 and Wayland), when the user starts a session, then Parley captures both system audio output and the microphone without the meeting app's involvement.
- AC2. Given a session is running, when a participant finishes a phrase, then the translated caption appears in ≤ 2.0 s at p50 and ≤ 3.5 s at p90 after the end of the phrase, measured on the reference setup.
- AC3. Given a session is running, when speech is captured, then each caption line shows the original text, the translation into the chosen output language, the source (remote vs. the user's mic) and a timestamp.
- AC4. Given Vietnamese/English mixed speech (code-switching), when it is captioned, then the source language is detected per segment without the user setting it, and it is correct in ≥ X% of segments in the code-switching part of the AC7 evaluation set. X is fixed at the plan step with the other thresholds.
- AC5. Given the caption window is open, when the user switches to another app, then it can stay on top of other windows on macOS, Windows and Linux X11. On Linux Wayland, where staying on top is not possible, it falls back to a normal window and says so.
- AC6. Given the user changes the output language mid-session, then new captions use the new language without restarting the session.

Quality
- AC7. Given the Vietnamese/English evaluation set defined at the plan step, when it is run through the reference providers, then translation quality and word error rate meet the thresholds set in the plan. The results are recorded in the repo.
- AC8. Given glossary entries exist, when a glossary term is spoken, then the term is spelled and translated as the glossary defines in ≥ 90% of its occurrences in the evaluation set.

Assist
- AC9. Given a session is running, when the user asks for a catch-up, then a summary of the last N minutes (default 3) in the user's language appears in ≤ 5 s, measured from the user's request to the full summary on screen.
- AC10. Given a session is running, when the user enters an intent in their own language, then 2–3 reply suggestions in the meeting language appear in ≤ 4 s, measured from the user submitting the intent to all suggestions on screen, and each can be copied with one action. Input is typed text; dictation is out of scope for the MVP.

After the meeting
- AC11. Given a session ended, when the user opens it, then Parley shows bilingual notes: summary, decisions and action items (owner if named), and exports them as Markdown. For a 60-minute meeting the notes are ready ≤ 60 s after the session ends.

Providers and configuration
- AC12. Given the adapter interfaces for STT and translation, when a new provider is added, then no code outside that adapter changes. The MVP ships at least: 2 cloud streaming STT providers, 1 local STT (whisper.cpp or faster-whisper), any OpenAI-compatible chat endpoint for translation (cloud or local such as Ollama), and DeepL.
- AC13. Given the user enters API keys, then they are stored in the OS keychain (Keychain, Credential Manager, Secret Service), never in plain-text files or logs. If no OS keychain is available or it is locked (for example Ubuntu without a running Secret Service such as gnome-keyring), Parley does not store the key, shows an error explaining how to enable or unlock the keychain, and never falls back to a file.
- AC14. Given a provider fails or times out mid-session, then the session keeps running, the user sees the error, and they can switch provider without losing the transcript so far.

Privacy and consent
- AC15. Given a session starts for the first time, then Parley tells the user that meeting audio is sent to the configured providers and that they are responsible for participants' consent, and the user must acknowledge this once.
- AC16. Given any session, then raw audio is never written to disk. Transcripts and notes are stored locally only and can be deleted per session.

Distribution
- AC17. Given a release build, then installers exist for macOS (signed and notarized .dmg), Windows (signed installer) and Linux (AppImage and .deb), and the app UI is localized in Vietnamese and English.

## Constraints

- Cross-platform from day one: macOS, Windows, Linux (Ubuntu). Proposed shell: Tauri v2 (Rust core, web UI). The choice is confirmed by Đông-SA's design at the plan step.
- Business model for the MVP: bring-your-own-key. Users configure their own providers, and Parley runs no backend. A managed offering is phase 3.
- Audio leaves the machine only to providers the user configured.
- Commercial product: every dependency and model must allow commercial use and redistribution. Licenses are checked at the plan step.
- No secrets in the repo. Code signing certificates live in CI secrets.

## Risks

- **System audio capture differs per OS.** macOS needs Screen Recording permission (ScreenCaptureKit or Core Audio taps). Windows uses WASAPI loopback. Linux uses PipeWire/PulseAudio monitor sources. Mitigation: stage-1 spikes on all three before any UI work.
- **Always-on-top on Wayland.** GNOME restricts it. Mitigation: spike plus the documented fallback in AC5.
- **Latency.** Streaming STT plus an LLM call can exceed 2 s. Mitigation: show partial captions, translate on stable segments, choose providers by benchmark.
- **Vietnamese STT quality** varies widely between providers. Mitigation: the evaluation set in AC7 decides the defaults.
- **Consent and privacy law** (GDPR, Vietnam's PDPD) when capturing other people's voices. Mitigation: AC15/AC16 and a security review of data flows.
- **Platform competition.** Teams and Meet keep improving. Parley's edge is cross-platform reach, Vietnamese quality, glossary and reply assist, so those get the quality bar.
- **Code signing cost and lead time** for Apple and Windows certificates. These need the requester's accounts.

## Open questions

None block the spec. These decisions are taken at the plan step:
- Reference providers and quality thresholds for AC2/AC7 — owner: Đông-SA with Diễm-QA, from the stage-1 benchmark.
- Security review of data flows (other participants' audio, transcripts sent to providers, API key storage) — owner: Hoàng-Security, as part of the plan step, before implementation starts.
- Apple Developer and Windows code-signing accounts — owner: duthaho, needed before the first release build (AC17), not before development.

## Rollout and rollback

- Internal alpha on the requester's team on all three OSes, with feedback collected per session.
- A private beta follows once AC1–AC16 pass on all three OSes.
- Updates go through the Tauri updater with a signed update feed. Rollback means re-publishing the previous version in the feed.
- No server side, so there is no data migration to roll back. Local data uses a versioned schema with forward migrations only.

## Plan

(added at the `plan` step)
