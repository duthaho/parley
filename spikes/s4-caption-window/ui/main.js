import { summarize, percentile } from "./stats.js";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const WARMUP_MS = 2000;

const NOTICES = {
  "wayland-normal":
    "Phiên Wayland này không cho cửa sổ luôn nổi trên cùng. Trên GNOME: Alt+Space → Always on Top.",
  linuxShare: "Cửa sổ này có thể hiện ra khi bạn chia sẻ màn hình.",
};

const els = {
  mode: document.getElementById("mode"),
  hud: document.getElementById("hud"),
  notice: document.getElementById("notice"),
  source: document.querySelector("#source span"),
  translation: document.querySelector("#translation span"),
};

const nowMs = () => performance.timeOrigin + performance.now();

const info = await invoke("window_info");
document.documentElement.dataset.mode = info.mode;
els.mode.textContent = `${info.os} · ${info.mode}${info.contentProtected ? " · ẩn khi share" : ""}`;

const notices = [];
if (info.mode === "wayland-normal") notices.push(NOTICES["wayland-normal"]);
if (info.os === "linux") notices.push(NOTICES.linuxShare);
if (notices.length) {
  els.notice.textContent = notices.join(" ");
  els.notice.hidden = false;
}

const startedAt = performance.now();
let recording = null;
const window1s = { latencies: [], frames: [], seqs: [] };

function record(field, value) {
  window1s[field].push(value);
  if (recording) recording[field].push(value);
}

let lastFrame = null;
function onFrame(ts) {
  if (lastFrame !== null) record("frames", ts - lastFrame);
  lastFrame = ts;
  requestAnimationFrame(onFrame);
}
requestAnimationFrame(onFrame);

await listen("caption", ({ payload }) => {
  els.source.textContent = payload.source;
  els.translation.textContent = payload.translation;
  record("seqs", payload.seq);
  requestAnimationFrame(() => record("latencies", nowMs() - payload.emittedAtMs));
});

setInterval(() => {
  const p95 = percentile(window1s.latencies, 95);
  const worst = window1s.frames.length ? Math.max(...window1s.frames) : 0;
  els.hud.textContent =
    `${window1s.seqs.length} upd/s · p95 ${p95 === null ? "–" : p95.toFixed(0)} ms · khung chậm nhất ${worst.toFixed(0)} ms`;
  window1s.latencies = [];
  window1s.frames = [];
  window1s.seqs = [];
}, 1000);

if (info.benchSecs) {
  setTimeout(() => {
    recording = { latencies: [], frames: [], seqs: [] };
    const t0 = performance.now();
    setTimeout(() => {
      const r = recording;
      recording = null;
      const report = summarize({
        frameIntervals: r.frames,
        latencies: r.latencies,
        seqs: r.seqs,
        durationMs: performance.now() - t0,
      });
      invoke("report_bench", {
        report: {
          ...report,
          os: info.os,
          mode: info.mode,
          targetHz: info.updateHz,
          userAgent: navigator.userAgent,
          devicePixelRatio: window.devicePixelRatio,
          sinceStartMs: Math.round(performance.now() - startedAt),
        },
      });
    }, info.benchSecs * 1000);
  }, WARMUP_MS);
}
