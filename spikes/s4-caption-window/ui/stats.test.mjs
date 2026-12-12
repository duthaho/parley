import { test } from "node:test";
import assert from "node:assert/strict";
import { percentile, countMissing, summarize } from "./stats.js";

test("percentile uses nearest rank", () => {
  const v = [5, 1, 4, 2, 3, 10, 9, 8, 7, 6];
  assert.equal(percentile(v, 50), 5);
  assert.equal(percentile(v, 95), 10);
  assert.equal(percentile(v, 0), 1);
  assert.equal(percentile([], 50), null);
});

test("countMissing counts sequence gaps", () => {
  assert.equal(countMissing([1, 2, 3]), 0);
  assert.equal(countMissing([1, 2, 5, 6, 8]), 3);
});

test("summarize flags frames above the long-frame threshold", () => {
  const s = summarize({
    frameIntervals: [16, 17, 16, 80, 16, 51],
    latencies: [3, 4, 5],
    seqs: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
    durationMs: 1000,
  });
  assert.equal(s.updatesPerSec, 10);
  assert.equal(s.longFrames, 2);
  assert.equal(s.frameIntervalMs.max, 80);
  assert.equal(s.missingUpdates, 0);
});
