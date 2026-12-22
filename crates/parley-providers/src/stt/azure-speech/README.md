# Azure Speech

`azure-speech` registers a cloud streaming STT provider through inventory:

```json
{
  "endpoint": "wss://eastus.stt.speech.microsoft.com/speech/recognition/conversation/cognitiveservices/v1",
  "language": "vi-VN"
}
```

Use your resource's regional conversation endpoint. Existing HTTPS endpoint
profiles are converted to WSS inside the adapter; no settings migration is needed.
Queries and fragments are rejected. Save the resource key in `api_key`; only
`ProviderHttp::websocket` resolves its secret reference into the upgrade header
`Ocp-Apim-Subscription-Key`. The key is never placed in a URL or protocol body.
The shared TLS, redirect, proxy, LAN and response/message limits remain enforced.
The connection/message timeout is 15 seconds. Upgrade failures currently use the
shared client's network-error classification, including authentication rejection.

The adapter implements the Azure v1 conversation WebSocket protocol: a text
`speech.config` message, a streaming WAV header, then 16 kHz mono PCM16 in binary
messages as each 20 ms frame arrives. Binary messages have a two-byte big-endian
header length. Every message carries a request ID and timestamp. `speech.hypothesis`
produces `Partial`; `speech.phrase` produces `Final`, with the same utterance ID.
Azure timestamps (100 ns units) become milliseconds. Captions arrive while input
is still open; there is no local silence threshold or five-second batching.

`finish()` sends a header-only audio EOF after queued frames and drains results
until `turn.end`. During continuous input, a new turn gets a fresh request ID and
WAV header; only audio not yet acknowledged by a phrase is replayed. Acknowledged
PCM is released. At most 1,500 float frames (30 s) are queued and 1,500 PCM frames
(30 s) retained for replay, approximately 3 MB plus bounded metadata/event buffers.
Exhausting either bound reports a retryable network error rather than dropping
meeting audio. Close/drop cancels the worker and closes its socket.

A single regional hint overrides the configured locale. Short `vi`/`en` hints map
to `vi-VN`/`en-US`; other regionless/script-only hints fall back to the configured
locale. With zero or two meeting-language hints, the configured locale is used.
This adapter has partial/final streaming but no bilingual LID or custom vocabulary.
Health check opens the same stream, sends 100 ms of generated silence, signals EOF
and waits for completion. It may incur provider usage; it sends no meeting audio.

Protocol references: Microsoft's SDK
[message framing](https://github.com/microsoft/cognitive-services-speech-sdk-js/blob/master/src/common.speech/WebsocketMessageFormatter.ts),
[connection factory](https://github.com/microsoft/cognitive-services-speech-sdk-js/blob/master/src/common.speech/SpeechConnectionFactory.ts)
and [recognition lifecycle](https://github.com/microsoft/cognitive-services-speech-sdk-js/blob/master/src/common.speech/ServiceRecognizerBase.ts).
The adapter contains its own small protocol implementation and does not use the SDK.

New dependency declarations: `uuid` generates independent request/connection IDs;
`time` formats protocol timestamps; `sha1` and `base64` implement only the loopback
fixture's RFC 6455 upgrade acceptance. All already existed in Cargo.lock; no
package version changes. Test fixtures use raw Tokio sockets, not another network
client. Test-only handshake crates are normal dependency declarations because
AC12's manifest guard permits additions only under `[dependencies]`.

`tests.rs` verifies registered capabilities (including QA's AC12 test), partial
and final before EOF, binary audio framing, continuous-turn replay, locale
selection, malformed/error responses, bounded queue failure and socket cancellation.
The former REST/segmentation tests are replaced by checks of the corresponding
streaming protocol and lifecycle; QA's queue/close/drop checks remain exercised.
Run `cargo test -p parley-providers -p parley-provider-api --locked`.
Real Azure service interoperability, quality and latency remain for DUTH-251/DUTH-262;
these loopback fixtures do not claim live-key or native-OS acceptance.
