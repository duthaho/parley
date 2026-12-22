# Whisper HTTP

`whisper-http` registers an HTTP STT provider with two server dialects.
Its descriptor uses `Locality::Cloud` because the configured server can be on
loopback, another LAN machine, or a hosted service. Remote endpoints send meeting
audio off this machine. The cloud label remains even for loopback configurations;
check the endpoint before starting a meeting.

```json
{
  "endpoint": "http://127.0.0.1:8080",
  "backend": "whisper_cpp",
  "model": "small",
  "use_api_key": false
}
```

`endpoint` is the server base URL (no query/fragment). `whisper_cpp` appends
`/inference`; `faster_whisper` appends `/v1/audio/transcriptions` and submits
`model`. For whisper.cpp the server operator loads the model; the config value
does not change that server's loaded model. Both send multipart PCM WAV from RAM
with `response_format=json` and expect a `text` string. References:
[whisper.cpp server](https://github.com/ggml-org/whisper.cpp/blob/master/examples/server/README.md),
[faster-whisper-server / Speaches](https://github.com/speaches-ai/speaches).

Set `use_api_key=true` to send the optional `api_key` secret as Bearer auth.
The switch defaults to false so unauthenticated local servers need no secret.
All requests go through `ProviderHttp`: HTTPS verifies certificates; HTTP on
loopback is allowed; HTTP on another host requires the existing endpoint opt-in
and cannot carry credentials even with opt-in. There is no TLS bypass, custom
client, model download, or audio file on disk.

This adapter returns final segments only: 600 ms of quiet audio or 5 s continuous
audio ends a segment. `finish()` flushes the tail, then callers drain events.
At most 30 s queued and 5 s active audio are retained in RAM. Queue overflow
reports a retryable network error; close/drop cancels the worker. Each request
has a 15 s timeout. Segment timestamps are based on submitted audio, not words.
One language hint becomes the primary language code. Zero or two hints use
server autodetection (`language=auto` for whisper.cpp; omitted for faster-whisper).
Capabilities declare no LID because minimal JSON does not reliably include it;
vocabulary is unsupported. Health check transcribes 100 ms of generated silence.

`tests.rs` runs both wire protocols through registered trait objects with fake
servers, including optional auth, malformed output, errors and LAN rejection.
`segment.rs` is deliberately adapter-owned to preserve AC12 without changing
shared code. Azure uses a separate streaming worker. Run
`cargo test -p parley-providers -p parley-provider-api --locked` for these tests
and the common contracts/transport suite. Real-server quality and latency are
validated later in DUTH-251/DUTH-262.
