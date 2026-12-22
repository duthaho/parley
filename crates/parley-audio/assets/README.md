Silero VAD v5.1.2, MIT license in `LICENSE.silero`.

Source: https://github.com/snakers4/silero-vad/tree/6478567951ae5c9979ad7b234185b5515f4be7a1

File: `src/silero_vad/data/silero_vad.onnx`

SHA-256: `2623a2953f6ff3d2c1e61740c6cdb7168133479b267dfef114a4a3cc5bdd788f`

The pinned model is embedded at compile time; the app downloads no models or
runtimes. `ort-sys` downloads a platform-specific ONNX Runtime 1.22 CPU static
archive during build and verifies its SHA-256 from its packaged `dist.txt`.
Keep Microsoft ONNX Runtime's MIT/third-party notices when distributing.
