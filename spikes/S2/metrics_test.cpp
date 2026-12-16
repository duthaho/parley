#include "metrics.h"
#include <iostream>
#include <stdexcept>
#include <vector>

void check(bool condition) {
  if (!condition)
    throw std::runtime_error("metric assertion failed");
}
int main() {
  s2::Metrics m;
  check(m.packet(0, 160, false) < 0);
  m.packet(110, 160, false); // Exactly 100 ms missing: not > 100.
  check(m.gaps == 0);
  m.packet(221, 160, true);
  check(m.gaps == 1 && m.max_gap_ms == 101 && m.discontinuities == 1);
  m.reconnect(230);
  m.reconnect(300);
  check(m.packet(1230, 160, false) == 1000);
  check(m.reconnects == 1 && m.max_reconnect_ms == 1000 && m.gaps == 1);
  check(m.packet(1240, 160, false) < 0);
  m.record_gap(m.gap(1500)); // Include an outage still open at shutdown.
  check(m.gaps == 2 && m.max_gap_ms == 250);
  std::vector<float> audio(480, 0.5f);
  m.consume(audio.data(), 100, false);
  m.consume(audio.data(), 220, false);
  check(m.frames == 1 && m.nonzero_frames == 1 && m.peak == 0.5);
  m.consume(nullptr, 320, true);
  check(m.frames == 2 && m.nonzero_frames == 1);
  m.consume(audio.data(), 100, false);
  m.reconnect(1600);
  check(m.buffered == 0 && m.frame_energy == 0);
  check(s2::cpu_percent(10000000, 1000, 4) == 25);
  check(s2::cpu_percent(10000000, 0, 4) == 0);
  check(s2::permission_denied(0x80070005u));
  check(!s2::permission_denied(0x88890004u)); // DEVICE_INVALIDATED
  check(!s2::permission_denied(0));
  std::cout << "S2 metric tests passed (no capture/benchmark evidence)\n";
}
