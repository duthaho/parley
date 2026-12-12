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
| Windows 10 22H2 and Windows 11 | 4-core x86-64 CPU from 2020 or later (Intel Core i5-1135G7 or AMD Ryzen 5 5500U class), 8 GB RAM |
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
- Updates go through the Tauri updater with a signed update feed. The updater never installs a lower version, so rollback means rebuilding the previous code under a higher version number, then signing and publishing it.
- No server side, so there is no data migration to roll back. Local data uses a versioned schema with forward migrations only.

## Plan

Inputs: technical design by Đông-SA (PR #2, `docs/design/DUTH-240.md`), test plan by Diễm-QA and threat model by Hoàng-Security (comments on DUTH-240). Those three are the detailed source; this section records the decisions and the delivery split.

### Design summary

- Tauri v2 shell. The Rust core owns audio, VAD, providers, SQLite and keychain; the Svelte UI only renders. The webview has no direct network access.
- One pipeline per source (`remote` loopback, `mic`): capture 16 kHz → Silero VAD → streaming STT → segmenter (partial/final, language ID) → streaming translation with context and glossary → UI. Assist and notes read from SQLite on a separate pool so they never block captions. Latency budget for AC2: about 1.7 s p50, 3.2 s p90.
- Adapters (AC12): `SttProvider`/`SttStream`, `Translator` and `ChatModel` traits in `parley-provider-api`. Adapters self-register, and a CI check fails a provider PR that touches anything outside `parley-providers/src/<kind>/<id>/**`. Generic `openai-compatible` and `whisper-http` adapters cover most new providers by configuration.
- Capture (AC1): macOS 14.2+ Core Audio process tap, 13–14.1 ScreenCaptureKit; Windows WASAPI process loopback with endpoint fallback; Ubuntu monitor source via the PulseAudio API (works on PulseAudio and PipeWire).
- Caption window (AC5): on Wayland, use XWayland to stay on top; without XWayland, fall back to a normal window with a notice. The window is excluded from screen share on macOS and Windows.
- Storage (AC16): versioned SQLite schema, forward-only migrations, the app refuses a DB newer than it knows, per-session cascade delete with `secure_delete`. Keys (AC13): native `keyring` backends only, so a file fallback cannot be compiled in.
- Provisional reference providers: Soniox and Azure AI Speech for STT, a small fast model through `openai-compatible` for translation, DeepL. Spike S5 makes the final choice. Licenses of everything Parley ships were checked for commercial use; `cargo deny` enforces it in CI.

### Test plan summary

- OS matrix: macOS 13 on M1 8 GB, Windows 10 22H2, Windows 11, Ubuntu 22.04 and 24.04, each Ubuntu on X11 and Wayland. Every OS and display server is scored on its own; results are never averaged across machines.
- **Windows 10 decision:** latency is measured on Windows 10 with the same targets as Windows 11, because AC1 supports Windows 10. The reference-machine table now lists Windows 10 22H2.
- Unit and contract tests run against fake providers, audio fixtures and a controlled clock. Acceptance of capture, OS permissions, keychain, installers and latency uses real builds on real machines; Linux CI is not evidence for macOS or Windows.
- AC2 method: 3 independent runs per configuration, ≥ 300 phrases per run, both sources and both directions. The clock stops when the full translation is rendered. Slow samples, errors and timeouts are never dropped.
- Evaluation set v1: 6 hours of audio (3 h scripted meetings, 2 h code-switching, 1 h FLEURS read speech under CC-BY-4.0), split 2 h dev / 4 h held-out test with no shared speakers or scripts. 100 glossary entries with ≥ 500 occurrences in the test split. Self-recorded audio needs written consent for commercial evaluation and for sending to the named providers.
- Proposed thresholds:

| Criterion | Threshold |
|---|---|
| AC4 language ID (X) | ≥ 95% of segments in the code-switching test split |
| AC7 WER | EN ≤ 15%, VI ≤ 20% (syllable tokens, diacritics kept), code-switching ≤ 25% |
| AC7 translation | 2 blind bilingual raters, 1–5 scale: mean adequacy ≥ 4 and fluency ≥ 4 per direction, ≥ 90% of segments with adequacy ≥ 4, critical errors (negation, numbers, dates, owners, invented decisions) ≤ 1% |
| AC8 glossary | ≥ 90% overall and per direction; a hit needs both source spelling and target translation right |

- Language of a mixed segment is its dominant language by labeled VI/EN token count; ties are marked and reported apart.
- Thresholds are locked at the end of S5 using only the dev split. If a provider pair cannot meet them, Phương-CTO decides with duthaho before stage 2. Nobody lowers a bar after seeing the held-out test results.

### Threat model summary

Assets: other participants' speech, transcripts and notes, the user's API keys, and the integrity of installers and updates. Attackers considered: meeting participants (they control what reaches STT and the LLM), the local network, a compromised provider or update feed, other users and malware on the same machine.

Controls required before private beta (H), with the sub-issue that carries each:

- Only configured adapters reach the network; no content telemetry; crash reports off and free of content; webview CSP allows only IPC. (#1, #10)
- HTTPS/WSS with certificate checks for every cloud endpoint, no "skip TLS" option. Plain `http://` only to loopback; LAN `http://` needs an explicit per-endpoint opt-in with a warning, and no API key is sent over it. Cross-origin redirects drop auth headers. (#11)
- Keys only in the OS keychain; config stores references; no IPC command returns a key in clear, the UI only sees a masked key; keys are zeroized after use. Redaction of auth headers, query tokens and provider error bodies in logs and UI errors. (#11)
- No raw audio on disk in any build, verified by an automated test. (#10)
- DB directory `0700`/file `0600` (user-only ACL on Windows); session delete removes every related row and index, checkpoints the WAL and is verified by a marker search. (#10, #15)
- Meeting text is untrusted. LLMs for translation, assist and notes have no tools, no file or network access, and no path to settings. Output is rendered as plain text, never as HTML or auto-loading markdown. Assist and notes output is schema-validated and length-limited. Suggestions are only copied, never sent or spoken automatically. (#10, #14, #15)
- Parley opens no listening port. (#1)
- Signed updater feed with the private key only in CI secrets on protected tags; no downgrades. (#17)
- Logs hold metadata only by default; content-level debug logging is an explicit, warned, per-session opt-in. (#1, #10)

Release-level controls (M) — signing and notarization, SHA-256 and signatures for Linux packages, SHA-pinned Actions, `cargo audit`/`cargo deny`/`npm audit` gates, SBOM, model hash checks, HTML escaping in Markdown export, consent screen naming the enabled providers — are in the acceptance criteria of #2, #12, #15 and #17.

Accepted residual risk: a participant can still steer the wording of suggestions or notes through what they say. The controls above stop it from turning into actions or data leaks, and the user reads every suggestion before using it.

### Decisions recorded at this step

- **BYOK** for the MVP, confirmed by duthaho on 2026-12-11.
- **Rollback** (threat T6.2): updates never install a lower version. Rollback means rebuilding the previous code under a higher version number, then signing and publishing it. The Rollout section above is updated to match.
- **Windows 10** latency is measured, as above.
- **D1: SQLCipher.** Transcripts and notes are encrypted at rest with SQLCipher, key in the OS keychain. With no keychain, captions still work but session history is not stored. Decided by duthaho on 2026-12-12.
- **Plan approved** by duthaho on DUTH-240 on 2026-12-12.

### Decisions still needed from duthaho

| # | Decision | Recommendation | Needed before |
|---|---|---|---|
| D2 | Update feed hosting while the repo is private | A public releases-only repo | #17 (stage 4) |
| D3 | Apple Developer and Windows code-signing accounts | — | #17 (stage 4) |
| D4 | Resources: reference machines (or people on the team with them) for macOS, Windows 10/11 and Ubuntu; provider API keys for the benchmark (Soniox, Azure AI Speech, DeepL, one LLM endpoint); 12+ speakers from the team with signed consent for the evaluation recordings | — | Stage 1 (#3–#8) |

Legal review of GDPR/PDPD obligations is out of this plan's scope; it is needed before a beta with users outside the team.

### Sub-issues

One issue, one PR. Every issue links back to this spec and the design. "Sec" means the PR goes through `security_review` after code review; every issue goes through `qa`.

**Stage 1 — `todo`, in parallel unless a dependency is listed.** Before #1 starts, PR #2 (design) gets Trung-PM's review and Hoàng-Security's sign-off on its adapter, data-flow, storage and updater parts. The spikes and the evaluation set (#3–#9) do not wait for that.

| # | Issue | Goal and acceptance | Handler | Depends on | Sec |
|---|---|---|---|---|---|
| 1 | App skeleton | Tauri v2 workspace per design 3.1, `parley-provider-api` traits per 3.4, minimal Tauri capabilities, CSP per the threat model, no listening port, metadata-only logging; the app opens an empty window on all 3 OS | Quốc-BE | PR #2 reviewed | yes |
| 2 | CI and supply-chain gates | Build and test matrix on macOS, Windows, Ubuntu; SHA-pinned Actions; `cargo deny` (licenses and advisories), `cargo audit`, `npm audit` fail on High/Critical; no secrets exposed to fork PRs | Đà-DevOps | #1 | yes |
| 3 | Spike S1: macOS capture | Exit criteria of S1 in design §7; report in `docs/spikes/S1.md` | Quốc-BE | D4 machines | no |
| 4 | Spike S2: Windows capture | Exit criteria of S2, on Windows 10 22H2 and 11 | Quốc-BE | D4 machines | no |
| 5 | Spike S3: Linux capture | Exit criteria of S3, Ubuntu 22.04/24.04, X11 and Wayland | Quốc-BE | D4 machines | no |
| 6 | Spike S4: caption window | Exit criteria of S4; Wayland fallback notice; screen-share exclusion | Hiếu-FE | — | no |
| 7 | Spike S5 + S7: benchmark harness and provider choice | `tools/bench` replays eval audio in real time; reports AC2 latency per provider pair, WER and language-ID accuracy on the dev split, local whisper real-time factor; provider retention/training terms; picks the reference STT pair, translation model and local model; locks thresholds with Diễm-QA | Quốc-BE | #8 pilot set, D4 keys | no |
| 8 | Evaluation set v1 and rubric | Dev split first (≥ 30 min code-switching pilot early for #7), then the held-out test split; manifest with licenses, consent records and checksums; WER normalization script; translation rubric; glossary of 100 entries | Diễm-QA | D4 speakers | no |
| 9 | Spike S6: echo without headphones | Exit criteria of S6; decision on text dedupe vs AEC, with AEC license checked if chosen | Quốc-BE | — | no |

**Stage 2 — `backlog`.**

| # | Issue | Goal and acceptance | Handler | Depends on | Sec |
|---|---|---|---|---|---|
| 10 | Live bilingual captions end to end | Capture → VAD → one cloud STT → `openai-compatible` translation → caption window on all 3 OS; SQLCipher store (key in the keychain, history off without a keychain) with user-only permissions; no raw audio on disk (automated test); plain-text rendering; output language switch. AC1, AC2, AC3, AC5, AC6, AC16 (storage) | Quốc-BE | #1, #3–#7, #9 | yes |
| 11 | Provider settings and keychain | Generated settings UI, profiles, keychain with the no-keychain path, test connection, mid-session switch and failure handling; TLS, loopback/LAN `http://` policy, redirect and redaction rules; CI path guard for adapters. AC12 (mechanism), AC13, AC14 | Quốc-BE | #1, #2 | yes |

**Stage 3 — `backlog`, in parallel.**

| # | Issue | Goal and acceptance | Handler | Depends on | Sec |
|---|---|---|---|---|---|
| 12 | Remaining adapters | Second cloud STT, `whisper-local` (model SHA-256 checked), `whisper-http`, DeepL, each through the contract suite. AC12 | Quốc-BE | #11 | yes |
| 13 | Glossary and code-switching | Glossary editor and its use in STT hints and translation; per-segment language ID. AC4, AC8 | Quốc-BE | #10 | no |
| 14 | Catch-up and reply assist | Catch-up summary and 2–3 reply suggestions under the LLM controls of the threat model. AC9, AC10 | Quốc-BE | #10, #11 | yes |
| 15 | Notes, history and consent | Bilingual notes with decisions and action items, Markdown export with HTML escaped, session history and delete, first-run consent naming the enabled providers. AC11, AC15, AC16 (delete) | Hiếu-FE | #10, #11 | yes |
| 16 | Vietnamese and English UI | All UI strings localized; no untranslated or overflowing strings. AC17 (localization) | Hiếu-FE | #10 | no |

**Stage 4 — `backlog`.**

| # | Issue | Goal and acceptance | Handler | Depends on | Sec |
|---|---|---|---|---|---|
| 17 | Release pipeline | Signed and notarized .dmg, signed Windows installer, AppImage and .deb with checksums and signatures, signed update feed with no downgrade, SBOM. AC17 | Đà-DevOps | #12–#16, D2, D3 | yes |
| 18 | Final evaluation | Held-out test run on every reference machine; results, raw timings and reproduction steps recorded in the repo. AC2, AC4, AC7, AC8 and the release check of AC1–AC17 | Diễm-QA | #17 | no |
