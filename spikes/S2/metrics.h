#pragma once
#include <algorithm>
#include <cmath>
#include <cstddef>
#include <cstdint>

namespace s2 {
constexpr double dropout_threshold_ms = 100.0;
constexpr std::size_t frame_samples = 320; // 20 ms, 16 kHz, mono f32

// Independent of Windows: tests exercise calculations, never emulate OS
// capture.
struct Metrics {
  std::uint64_t packets = 0, samples = 0, frames = 0, nonzero_frames = 0;
  std::uint64_t gaps = 0, discontinuities = 0, reconnects = 0;
  std::size_t buffered = 0;
  double max_gap_ms = 0, max_reconnect_ms = 0;
  double frame_energy = 0, peak = 0;
  double last_packet_ms = -1, last_duration_ms = 0;
  double reconnect_since_ms = -1;

  void reconnect(double now) {
    if (reconnect_since_ms < 0)
      reconnect_since_ms =
          now; // Preserve earliest notification across retries.
    last_packet_ms = -1;
    buffered = 0;
    frame_energy = 0;
  }
  double gap(double now) const {
    return last_packet_ms < 0
               ? 0
               : std::max(0.0, now - last_packet_ms - last_duration_ms);
  }
  void record_gap(double ms) {
    if (ms > dropout_threshold_ms) {
      ++gaps;
      max_gap_ms = std::max(max_gap_ms, ms);
    }
  }
  double packet(double now, std::size_t count, bool discontinuity) {
    record_gap(gap(now));
    double recovery = -1;
    if (reconnect_since_ms >= 0) {
      recovery = now - reconnect_since_ms;
      max_reconnect_ms = std::max(max_reconnect_ms, recovery);
      ++reconnects;
      reconnect_since_ms = -1;
    }
    last_packet_ms = now;
    last_duration_ms = static_cast<double>(count) / 16.0;
    ++packets;
    samples += count;
    if (discontinuity)
      ++discontinuities;
    return recovery;
  }
  void consume(const float *data, std::size_t count, bool silent) {
    for (std::size_t i = 0; i < count; ++i) {
      const double value = silent ? 0 : static_cast<double>(data[i]);
      peak = std::max(peak, std::abs(value));
      frame_energy += value * value;
      if (++buffered == frame_samples) {
        ++frames;
        if (frame_energy > 1e-10)
          ++nonzero_frames;
        buffered = 0;
        frame_energy = 0;
      }
    }
  }
};

inline double cpu_percent(std::uint64_t process_100ns, double wall_ms,
                          unsigned cores) {
  return wall_ms > 0 && cores > 0
             ? static_cast<double>(process_100ns) / (wall_ms * 100.0 * cores)
             : 0;
}
inline bool permission_denied(std::uint32_t hr) {
  return hr ==
         0x80070005u; // E_ACCESSDENIED, never infer from silence/no device.
}
} // namespace s2
