# Azure Speech

`azure-speech` registers an STT provider through inventory. Configuration:

```json
{
  "endpoint": "https://eastus.stt.speech.microsoft.com/speech/recognition/conversation/cognitiveservices/v1",
  "language": "vi-VN"
}
```

Use the endpoint for your Azure Speech resource/region. Save its resource key
in the separate `api_key` secret field. Requests use an opaque secret reference
in `Ocp-Apim-Subscription-Key`; credentials never enter config or audio buffers.

Implements [Azure's short-audio REST API](https://learn.microsoft.com/en-us/azure/ai-services/speech-service/rest-speech-to-text-short)
with 16 kHz mono PCM WAV, `format=simple`, and final results only. No SDK or new
dependency is required. This is a segmented adapter, not a partial-result stream.
It ends a segment after 600 ms of quiet audio or 5 s of continuous audio and
flushes remaining audio on `finish()`. Buffers hold at most 30 s queued plus
5 s active audio, entirely in RAM. A full input queue reports a retryable network
error instead of silently dropping audio. Dropping/closing a stream cancels its worker.

A single hint with a region overrides `language` (for example `ja-JP`).
The short hints `vi` and `en` map to `vi-VN` and `en-US`. Other hints without
a region (for example `ja`, `fr`, or `zh-Hans`) use the configured language,
as do no hint or two meeting-language hints.
The short-audio API cannot do bilingual language identification; the capability
declares no LID, no vocabulary, and one usable hint. For bilingual meetings choose
the dominant language explicitly. Unsupported languages are rejected by Azure.
Result timestamps cover the submitted segment, not word-level alignment.

All networking goes through `ProviderHttp`: certificate verification, timeout
(15 s), redirects, response limits, secret redaction, and HTTP/LAN policy are
unchanged. Health check transcribes 100 ms of in-memory silence (may count toward
provider usage); it never sends meeting text. NoMatch/silence yields no caption.

`tests.rs` exercises the registered trait object against a loopback fake server;
`segment.rs` tests segmentation, bounded chunks, WAV bytes and EOF draining.
Run `cargo test -p parley-providers -p parley-provider-api --locked` for these
and the common contracts/transport suite. Real-key quality, code-switching and
latency acceptance remain in DUTH-251/DUTH-262; no benchmark claim is made here.
