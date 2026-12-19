import math
import os
from pathlib import Path
import struct
import subprocess
import time
import wave

repo = Path(__file__).resolve().parents[1]
directory = repo / 'output' / 'pulse'
directory.mkdir(mode=0o700, exist_ok=True)
env = dict(os.environ, PULSE_SERVER='unix:' + str(directory / 's'), PULSE_RUNTIME_PATH=str(directory), PULSE_COOKIE=str(directory / 'cookie'), PULSE_STATE_PATH=str(directory))
(directory / 'cookie').write_bytes(os.urandom(256))
log = (directory / 'server.log').open('w')
daemon = subprocess.Popen(['pulseaudio', '-n', '--daemonize=no', '--use-pid-file=no', '--exit-idle-time=-1', '--disable-shm=true', '--high-priority=no', f'--load=module-native-protocol-unix socket={directory / "s"} auth-cookie={directory / "cookie"}', '--load=module-null-sink sink_name=parley_test'], cwd=directory, env=env, stdout=log, stderr=log)
player = None
try:
    for _ in range(100):
        if (directory / 's').exists():
            break
        if daemon.poll() is not None:
            raise RuntimeError((directory / 'server.log').read_text())
        time.sleep(0.05)
    else:
        raise RuntimeError('Pulse startup timed out')
    tone = directory / 'input.wav'
    with wave.open(str(tone), 'wb') as file:
        file.setparams((1, 2, 16000, 0, 'NONE', 'not compressed'))
        file.writeframes(b''.join(struct.pack('<h', int(16000 * math.sin(2 * math.pi * 440 * i / 16000))) for i in range(80000)))
    player = subprocess.Popen(['paplay', '--device=parley_test', 'input.wav'], cwd=directory, env=env, stdout=subprocess.DEVNULL, stderr=log)
    subprocess.run([str(repo / 'target/debug/examples/pulse_smoke'), 'parley_test.monitor'], cwd=directory, env=env, check=True, timeout=15)
finally:
    if player and player.poll() is None:
        player.terminate()
        player.wait(timeout=5)
    daemon.terminate()
    daemon.wait(timeout=5)
    log.close()
    (directory / 'input.wav').unlink(missing_ok=True)
