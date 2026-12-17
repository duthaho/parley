// Windows SDK only. No raw audio, device names, or meeting content is written.
#include <windows.h>

#include "metrics.h"
#include <atomic>
#include <audioclient.h>
#include <audioclientactivationparams.h>
#include <chrono>
#include <conio.h>
#include <filesystem>
#include <fstream>
#include <iomanip>
#include <iostream>
#include <mmdeviceapi.h>
#include <stdexcept>
#include <string>

using Clock = std::chrono::steady_clock;
const auto epoch = Clock::now();
double now_ms() {
  return std::chrono::duration<double, std::milli>(Clock::now() - epoch)
      .count();
}

template <class T> struct Ptr {
  T *p = nullptr;
  ~Ptr() { reset(); }
  Ptr() = default;
  Ptr(const Ptr &) = delete;
  Ptr &operator=(const Ptr &) = delete;
  void reset() {
    if (p) {
      p->Release();
      p = nullptr;
    }
  }
  T **put() {
    reset();
    return &p;
  }
  T *operator->() const { return p; }
};
struct Handle {
  HANDLE h = CreateEventW(nullptr, FALSE, FALSE, nullptr);
  ~Handle() {
    if (h)
      CloseHandle(h);
  }
};
void require(HRESULT hr) {
  if (FAILED(hr))
    throw hr;
}

struct Log {
  std::ofstream events, metrics, summary;
  explicit Log(const std::filesystem::path &dir)
      : events(dir / "events.csv"), metrics(dir / "metrics.csv"),
        summary(dir / "summary.csv") {
    if (!events || !metrics || !summary)
      throw std::runtime_error("Cannot create result files");
    events.exceptions(std::ios::failbit | std::ios::badbit);
    metrics.exceptions(std::ios::failbit | std::ios::badbit);
    summary.exceptions(std::ios::failbit | std::ios::badbit);
    events << "elapsed_ms,source,event,hresult,value_ms,backend\n";
    metrics << "elapsed_ms,cpu_machine_percent,source,backend,packets,samples_"
               "16k,frames_20ms,nonzero_frames,peak,delivery_gaps_gt100ms,max_"
               "gap_ms,discontinuities\n";
    summary
        << "source,backend,packets,samples_16k,frames_20ms,nonzero_frames,"
           "delivery_gaps_gt100ms,max_gap_ms,discontinuities,reconnects,max_"
           "reconnect_ms,pending_reconnect_ms,permission_denied,errors\n";
  }
  void event(const char *source, const char *name, HRESULT hr, double value,
             const char *backend) {
    events << std::fixed << std::setprecision(3) << now_ms() << ',' << source
           << ',' << name << ",0x" << std::hex << static_cast<unsigned long>(hr)
           << std::dec << ',' << value << ',' << backend << '\n';
    events.flush();
    std::cout << source << ": " << name << " hr=0x" << std::hex
              << static_cast<unsigned long>(hr) << std::dec << " ms=" << value
              << '\n';
  }
};

// COM callback is agile through the free-threaded marshaler. The async
// operation retains it if activation times out; its event/parameters stay alive
// until completion.
class Activation final : public IActivateAudioInterfaceCompletionHandler {
  std::atomic<ULONG> refs{1};
  Ptr<IUnknown> marshaler;

public:
  Handle done;
  HRESULT result = E_PENDING;
  Ptr<IAudioClient> client;
  AUDIOCLIENT_ACTIVATION_PARAMS params{};
  PROPVARIANT variant{};
  Activation() {
    require(CoCreateFreeThreadedMarshaler(this, marshaler.put()));
    if (!done.h)
      throw HRESULT_FROM_WIN32(GetLastError());
    params.ActivationType = AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK;
    params.ProcessLoopbackParams.TargetProcessId = GetCurrentProcessId();
    params.ProcessLoopbackParams.ProcessLoopbackMode =
        PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE;
    variant.vt = VT_BLOB;
    variant.blob.cbSize = static_cast<ULONG>(sizeof(params));
    variant.blob.pBlobData = reinterpret_cast<BYTE *>(&params);
  }
  HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out) override {
    if (!out)
      return E_POINTER;
    *out = nullptr;
    if (iid == __uuidof(IUnknown) ||
        iid == __uuidof(IActivateAudioInterfaceCompletionHandler)) {
      *out = static_cast<IActivateAudioInterfaceCompletionHandler *>(this);
      AddRef();
      return S_OK;
    }
    return marshaler->QueryInterface(iid, out);
  }
  ULONG STDMETHODCALLTYPE AddRef() override { return ++refs; }
  ULONG STDMETHODCALLTYPE Release() override {
    const auto n = --refs;
    if (!n)
      delete this;
    return n;
  }
  HRESULT STDMETHODCALLTYPE
  ActivateCompleted(IActivateAudioInterfaceAsyncOperation *op) override {
    Ptr<IUnknown> unknown;
    HRESULT activated = E_FAIL;
    result = op->GetActivateResult(&activated, unknown.put());
    if (SUCCEEDED(result))
      result = activated;
    if (SUCCEEDED(result))
      result = unknown->QueryInterface(__uuidof(IAudioClient),
                                       reinterpret_cast<void **>(client.put()));
    SetEvent(done.h);
    return S_OK;
  }
};

// Notification timestamps are monotonic; callback threads never touch log
// files.
class Notifications final : public IMMNotificationClient {
  std::atomic<ULONG> refs{1};

public:
  std::atomic<double> render{-1}, mic{-1};
  HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out) override {
    if (!out)
      return E_POINTER;
    *out = nullptr;
    if (iid != __uuidof(IUnknown) && iid != __uuidof(IMMNotificationClient))
      return E_NOINTERFACE;
    *out = static_cast<IMMNotificationClient *>(this);
    AddRef();
    return S_OK;
  }
  ULONG STDMETHODCALLTYPE AddRef() override { return ++refs; }
  ULONG STDMETHODCALLTYPE Release() override {
    const auto n = --refs;
    if (!n)
      delete this;
    return n;
  }
  HRESULT STDMETHODCALLTYPE OnDefaultDeviceChanged(EDataFlow flow, ERole role,
                                                   LPCWSTR) override {
    if (role == eConsole) {
      auto &stamp = flow == eRender ? render : mic;
      double empty = -1;
      stamp.compare_exchange_strong(empty, now_ms());
    }
    return S_OK;
  }
  HRESULT STDMETHODCALLTYPE OnDeviceStateChanged(LPCWSTR, DWORD) override {
    return S_OK;
  }
  HRESULT STDMETHODCALLTYPE OnDeviceAdded(LPCWSTR) override { return S_OK; }
  HRESULT STDMETHODCALLTYPE OnDeviceRemoved(LPCWSTR) override { return S_OK; }
  HRESULT STDMETHODCALLTYPE OnPropertyValueChanged(LPCWSTR,
                                                   const PROPERTYKEY) override {
    return S_OK;
  }
};

struct Source {
  const char *name;
  const bool mic, force_endpoint;
  const char *backend = "none";
  Ptr<IAudioClient> client;
  Ptr<IAudioCaptureClient> capture;
  Handle ready;
  s2::Metrics stats;
  bool denied = false, ever_started = false;
  unsigned errors = 0;
  double retry_at = 0, started_at = 0;
  Source(const char *n, bool m, bool force)
      : name(n), mic(m), force_endpoint(force) {
    if (!ready.h)
      throw HRESULT_FROM_WIN32(GetLastError());
  }
  ~Source() { close(); }
  void close() {
    if (client.p)
      client->Stop();
    capture.reset();
    client.reset();
  }
  void initialize() {
    WAVEFORMATEX format{};
    format.wFormatTag = WAVE_FORMAT_IEEE_FLOAT;
    format.nChannels = 1;
    format.nSamplesPerSec = 16000;
    format.wBitsPerSample = 32;
    format.nBlockAlign = 4;
    format.nAvgBytesPerSec = 64000;
    const DWORD flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK |
                        AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM |
                        AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY |
                        (mic ? 0 : AUDCLNT_STREAMFLAGS_LOOPBACK);
    // Shared event-driven streams require duration and periodicity to be zero.
    // Wait on ready below; do not poll a minimum-size buffer with Sleep.
    require(client->Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 0, 0, &format,
                               nullptr));
    require(client->SetEventHandle(ready.h));
    require(client->GetService(__uuidof(IAudioCaptureClient),
                               reinterpret_cast<void **>(capture.put())));
  }
  void process() {
    backend = "process_exclude_self";
    Ptr<Activation> activation;
    activation.p = new Activation;
    Ptr<IActivateAudioInterfaceAsyncOperation> operation;
    require(ActivateAudioInterfaceAsync(
        VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, __uuidof(IAudioClient),
        &activation->variant, activation.p, operation.put()));
    const DWORD wait = WaitForSingleObject(activation->done.h, 3000);
    if (wait != WAIT_OBJECT_0)
      throw HRESULT_FROM_WIN32(wait == WAIT_TIMEOUT ? ERROR_TIMEOUT
                                                    : GetLastError());
    require(activation->result);
    client.p = activation->client.p;
    client->AddRef();
    initialize();
  }
  void endpoint(IMMDeviceEnumerator *enumerator) {
    backend = mic ? "microphone" : "endpoint_loopback";
    Ptr<IMMDevice> device;
    require(enumerator->GetDefaultAudioEndpoint(mic ? eCapture : eRender,
                                                eConsole, device.put()));
    require(device->Activate(__uuidof(IAudioClient), CLSCTX_ALL, nullptr,
                             reinterpret_cast<void **>(client.put())));
    initialize();
  }
  void open(IMMDeviceEnumerator *enumerator, Log &log) {
    if (denied || now_ms() < retry_at)
      return;
    try {
      if (!mic && !force_endpoint) {
        try {
          process();
        } catch (HRESULT hr) {
          if (s2::permission_denied(static_cast<std::uint32_t>(hr))) {
            log.event(name, "process_access_denied", hr, 0, backend);
            throw;
          }
          log.event(name, "process_fallback", hr, 0, backend);
          close();
          endpoint(enumerator);
        }
      } else
        endpoint(enumerator);
      UINT32 buffer_frames = 0;
      require(client->GetBufferSize(&buffer_frames));
      log.event(name, "capture_buffer_capacity", S_OK,
                static_cast<double>(buffer_frames) / 16.0, backend);
      require(client->Start());
      started_at = now_ms();
      ever_started = true;
      log.event(name, "started_16k_mono_f32", S_OK, 0, backend);
    } catch (HRESULT hr) {
      failure(hr, log);
    }
  }
  void failure(HRESULT hr, Log &log) {
    ++errors;
    denied = s2::permission_denied(static_cast<std::uint32_t>(hr));
    const double stamp = now_ms();
    stats.record_gap(stats.gap(stamp));
    if (ever_started)
      stats.reconnect(stamp);
    close();
    retry_at = stamp + 100;
    log.event(name, denied ? "CAPTURE_PERMISSION_DENIED" : "CAPTURE_FAILED", hr,
              0, backend);
  }
  void device_change(double stamp, Log &log) {
    if (stamp < 0 || denied)
      return;
    stats.record_gap(stats.gap(stamp));
    stats.reconnect(stamp);
    close();
    retry_at = 0;
    log.event(name, "default_device_changed", S_OK, stamp, backend);
  }
  void drain(Log &log) {
    if (!capture.p)
      return;
    try {
      UINT32 pending = 0;
      require(capture->GetNextPacketSize(&pending));
      while (pending) {
        BYTE *data = nullptr;
        UINT32 frames = 0;
        DWORD flags = 0;
        require(capture->GetBuffer(&data, &frames, &flags, nullptr, nullptr));
        const double stamp = now_ms();
        const double gap = stats.gap(stamp);
        const bool first = stats.last_packet_ms < 0;
        const double recovery =
            stats.packet(stamp, frames,
                         (flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY) != 0);
        stats.consume(reinterpret_cast<float *>(data), frames,
                      (flags & AUDCLNT_BUFFERFLAGS_SILENT) != 0);
        require(capture->ReleaseBuffer(frames));
        if (gap > s2::dropout_threshold_ms)
          log.event(name, "delivery_gap_gt100ms", S_OK, gap, backend);
        if (recovery >= 0)
          log.event(name, "reconnected_first_packet", S_OK, recovery, backend);
        else if (first)
          log.event(name, "first_packet", S_OK, stamp - started_at, backend);
        require(capture->GetNextPacketSize(&pending));
      }
    } catch (HRESULT hr) {
      failure(hr, log);
    }
  }
  void sample(Log &log, double cpu) const {
    const auto &s = stats;
    log.metrics << std::fixed << std::setprecision(3) << now_ms() << ',' << cpu
                << ',' << name << ',' << backend << ',' << s.packets << ','
                << s.samples << ',' << s.frames << ',' << s.nonzero_frames
                << ',' << s.peak << ',' << s.gaps << ',' << s.max_gap_ms << ','
                << s.discontinuities << '\n';
  }
  void finish(Log &log) {
    const double gap = stats.gap(now_ms());
    stats.record_gap(gap);
    if (gap > s2::dropout_threshold_ms)
      log.event(name, "open_delivery_gap_at_stop", S_OK, gap, backend);
    const auto &s = stats;
    log.summary << name << ',' << backend << ',' << s.packets << ','
                << s.samples << ',' << s.frames << ',' << s.nonzero_frames
                << ',' << s.gaps << ',' << s.max_gap_ms << ','
                << s.discontinuities << ',' << s.reconnects << ','
                << s.max_reconnect_ms << ','
                << (s.reconnect_since_ms < 0 ? 0
                                             : now_ms() - s.reconnect_since_ms)
                << ',' << denied << ',' << errors << '\n';
    close();
  }
};

std::uint64_t process_time() {
  FILETIME create{}, exit{}, kernel{}, user{};
  if (!GetProcessTimes(GetCurrentProcess(), &create, &exit, &kernel, &user))
    throw HRESULT_FROM_WIN32(GetLastError());
  auto ticks = [](FILETIME t) {
    return (static_cast<std::uint64_t>(t.dwHighDateTime) << 32) |
           t.dwLowDateTime;
  };
  return ticks(kernel) + ticks(user);
}
std::atomic<bool> stopped{false};
BOOL WINAPI stop_handler(DWORD kind) {
  if (kind == CTRL_C_EVENT || kind == CTRL_BREAK_EVENT) {
    stopped = true;
    return TRUE;
  }
  return FALSE;
}

int wmain(int argc, wchar_t **argv) {
  try {
    if (argc != 4 || (std::wstring(argv[3]) != L"auto" &&
                      std::wstring(argv[3]) != L"endpoint"))
      throw std::runtime_error(
          "Usage: s2_capture RESULT_DIRECTORY SECONDS auto|endpoint");
    std::size_t parsed = 0;
    const int seconds = std::stoi(argv[2], &parsed);
    if (parsed != std::wstring(argv[2]).size() || seconds < 1 ||
        seconds > 10800)
      throw std::runtime_error("SECONDS must be 1..10800");
    Log log{std::filesystem::path(argv[1])};
    require(CoInitializeEx(nullptr, COINIT_MULTITHREADED));
    struct Apartment {
      ~Apartment() { CoUninitialize(); }
    } apartment;
    Ptr<IMMDeviceEnumerator> enumerator;
    require(CoCreateInstance(__uuidof(MMDeviceEnumerator), nullptr, CLSCTX_ALL,
                             __uuidof(IMMDeviceEnumerator),
                             reinterpret_cast<void **>(enumerator.put())));
    Ptr<Notifications> notifications;
    notifications.p = new Notifications;
    require(enumerator->RegisterEndpointNotificationCallback(notifications.p));
    struct Registration {
      IMMDeviceEnumerator *enumerator;
      Notifications *notifications;
      ~Registration() {
        enumerator->UnregisterEndpointNotificationCallback(notifications);
      }
    } registration{enumerator.p, notifications.p};
    Source remote("remote", false, std::wstring(argv[3]) == L"endpoint"),
        mic("mic", true, false);
    const HANDLE capture_events[] = {remote.ready.h, mic.ready.h};
    SYSTEM_INFO info{};
    GetSystemInfo(&info);
    SetConsoleCtrlHandler(stop_handler, TRUE);
    auto previous_cpu = process_time();
    double previous_sample = now_ms(), start = now_ms();
    double cpu_sum = 0, cpu_max = 0;
    unsigned cpu_samples = 0;
    std::cout
        << "Capturing metadata only. Q: stop and save; M: scenario marker.\n";
    while (!stopped && now_ms() - start < seconds * 1000.0) {
      remote.device_change(notifications->render.exchange(-1), log);
      mic.device_change(notifications->mic.exchange(-1), log);
      if (!remote.client.p)
        remote.open(enumerator.p, log);
      if (!mic.client.p)
        mic.open(enumerator.p, log);
      remote.drain(log);
      mic.drain(log);
      if (remote.denied || mic.denied)
        break; // Clean stop; no bypass/retry of denied permission.
      if (_kbhit()) {
        const int key = _getch();
        if (key == 'q' || key == 'Q')
          stopped = true;
        if (key == 'm' || key == 'M')
          log.event("both", "manual_marker", S_OK, 0, "none");
      }
      const double stamp = now_ms();
      if (stamp - previous_sample >= 1000) {
        const auto current_cpu = process_time();
        const double cpu =
            s2::cpu_percent(current_cpu - previous_cpu, stamp - previous_sample,
                            info.dwNumberOfProcessors);
        cpu_sum += cpu;
        cpu_max = std::max(cpu_max, cpu);
        ++cpu_samples;
        remote.sample(log, cpu);
        mic.sample(log, cpu);
        log.metrics.flush();
        previous_cpu = current_cpu;
        previous_sample = stamp;
      }
      // Both sources are drained on every wake. Timeout keeps keyboard input,
      // device notifications and retries responsive even when no audio arrives.
      const DWORD wait = WaitForMultipleObjects(2, capture_events, FALSE, 10);
      if (wait == WAIT_FAILED)
        throw HRESULT_FROM_WIN32(GetLastError());
    }
    remote.finish(log);
    mic.finish(log);
    log.summary.flush();
    log.metrics.flush();
    log.event("both", "run_duration", S_OK, now_ms() - start, "none");
    std::ofstream cpu{std::filesystem::path(argv[1]) / "cpu.csv"};
    if (!cpu)
      throw std::runtime_error("Cannot create cpu.csv");
    cpu.exceptions(std::ios::failbit | std::ios::badbit);
    cpu << "samples,mean_machine_percent,max_machine_percent,logical_"
           "processors\n"
        << cpu_samples << ',' << (cpu_samples ? cpu_sum / cpu_samples : 0)
        << ',' << cpu_max << ',' << info.dwNumberOfProcessors << '\n';
    cpu.flush();
    if (remote.denied || mic.denied)
      return 3;
    return remote.stats.packets && mic.stats.packets ? 0 : 2;
  } catch (HRESULT hr) {
    std::cerr << "Fatal HRESULT 0x" << std::hex
              << static_cast<unsigned long>(hr) << '\n';
    return 1;
  } catch (const std::exception &e) {
    std::cerr << e.what() << '\n';
    return 1;
  }
}
