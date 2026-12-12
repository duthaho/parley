export const LONG_FRAME_MS = 50;

export function percentile(values, p) {
  if (values.length === 0) return null;
  const sorted = [...values].sort((a, b) => a - b);
  const idx = Math.min(sorted.length - 1, Math.ceil((p / 100) * sorted.length) - 1);
  return sorted[Math.max(0, idx)];
}

function round(v) {
  return v === null ? null : Math.round(v * 10) / 10;
}

function describe(values) {
  return {
    n: values.length,
    p50: round(percentile(values, 50)),
    p95: round(percentile(values, 95)),
    p99: round(percentile(values, 99)),
    max: round(values.length ? Math.max(...values) : null),
  };
}

export function countMissing(seqs) {
  let missing = 0;
  for (let i = 1; i < seqs.length; i++) {
    const gap = seqs[i] - seqs[i - 1] - 1;
    if (gap > 0) missing += gap;
  }
  return missing;
}

export function summarize({ frameIntervals, latencies, seqs, durationMs }) {
  const longFrames = frameIntervals.filter((d) => d > LONG_FRAME_MS).length;
  return {
    durationMs: Math.round(durationMs),
    updatesPerSec: round((seqs.length * 1000) / durationMs),
    missingUpdates: countMissing(seqs),
    eventToFrameMs: describe(latencies),
    frameIntervalMs: describe(frameIntervals),
    longFrames,
    longFrameThresholdMs: LONG_FRAME_MS,
  };
}
