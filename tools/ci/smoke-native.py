#!/usr/bin/env python3
"""Capture blank-window startup evidence on a native GitHub-hosted runner."""
import ctypes
import ipaddress
import json
import os
from pathlib import Path
import platform
import subprocess
import sys
import time

OUT = Path("output/desktop-smoke")


def run(*args):
    return subprocess.check_output(args, text=True)


def windows_window(pid):
    from ctypes import wintypes
    user = ctypes.windll.user32
    user.IsWindowVisible.argtypes = [wintypes.HWND]
    user.GetWindowThreadProcessId.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.DWORD)]
    user.GetWindowTextW.argtypes = [wintypes.HWND, wintypes.LPWSTR, ctypes.c_int]
    found = []
    callback_type = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)

    @callback_type
    def visit(hwnd, _):
        owner = wintypes.DWORD()
        user.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        title = ctypes.create_unicode_buffer(512)
        user.GetWindowTextW(hwnd, title, 512)
        if owner.value == pid and user.IsWindowVisible(hwnd) and title.value == "Parley":
            found.append({"handle": hwnd, "pid": pid, "title": title.value})
        return True

    user.EnumWindows(visit, 0)
    return found[0] if found else None


def process_tree(pid):
    if sys.platform == "win32":
        raw = run("powershell", "-NoProfile", "-Command",
                  "Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId | ConvertTo-Json -Compress")
        rows = [(int(p["ProcessId"]), int(p["ParentProcessId"])) for p in json.loads(raw)]
    else:
        rows = [tuple(map(int, line.split())) for line in run("ps", "-axo", "pid=,ppid=").splitlines()]
    owned = {pid}
    while True:
        children = {child for child, parent in rows if parent in owned}
        if children <= owned:
            return owned
        owned |= children


def connected_udp_peer(endpoint):
    """Only a concrete remote IP/port proves a connected datagram socket.

    Wildcards, zero ports and unrecognised formats remain listener candidates.
    """
    try:
        host, port = endpoint.rsplit(":", 1)
        return (0 < int(port) <= 65535
                and not ipaddress.ip_address(host.strip("[]")).is_unspecified)
    except ValueError:
        return False


def listeners(pids):
    if sys.platform == "win32":
        raw = run("netstat", "-ano")
        matches = []
        for line in raw.splitlines():
            fields = line.split()
            if fields and fields[0] in ("TCP", "UDP") and fields[-1].isdigit():
                listening = (fields[0] == "TCP" and "LISTENING" in fields)
                listening |= (fields[0] == "UDP" and not connected_udp_peer(fields[2]))
                if int(fields[-1]) in pids and listening:
                    matches.append(line)
        return raw, matches
    # lsof returns 1 for an empty match. Treat other failures as errors.
    result = subprocess.run(["lsof", "-nP", "-a", "-p", ",".join(map(str, sorted(pids))), "-i"],
                            text=True, capture_output=True)
    if result.returncode not in (0, 1) or result.stderr:
        raise RuntimeError(f"lsof failed: {result.stderr}")
    return result.stdout, [line for line in result.stdout.splitlines()
                           if "(LISTEN)" in line or " UDP " in line]


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "metadata.json").write_text(json.dumps({
        "os": platform.platform(), "architecture": platform.machine(),
        "commit": run("git", "rev-parse", "HEAD").strip(), "build": "debug, static frontend",
        "runner": os.environ.get("ImageVersion"),
    }, indent=2))
    app = None
    try:
        with (OUT / "app.log").open("w") as log:
            app = subprocess.Popen([str(Path(sys.argv[1]).resolve())], stdout=log, stderr=subprocess.STDOUT)
            deadline = time.monotonic() + 90
            while time.monotonic() < deadline:
                if app.poll() is not None:
                    raise RuntimeError(f"App exited with {app.returncode}")
                if sys.platform == "win32":
                    window = windows_window(app.pid)
                else:
                    raw = run("swift", "tools/ci/window-macos.swift", str(app.pid)).strip()
                    window = json.loads(raw) if raw else None
                if window and "event=main_window_ready" in (OUT / "app.log").read_text():
                    break
                time.sleep(1)
            else:
                raise RuntimeError("No visible app-owned window + startup-ready event")
            (OUT / "window.json").write_text(json.dumps(window, indent=2))
            time.sleep(3)
            if sys.platform == "win32":
                subprocess.run(["powershell", "-NoProfile", "-File", "tools/ci/screenshot-windows.ps1",
                                str((OUT / "window.png").resolve())], check=True)
            else:
                subprocess.run(["screencapture", "-x", "-l", str(window["id"]), str(OUT / "window.png")], check=True)
            for sample in range(3):
                if app.poll() is not None:
                    raise RuntimeError("App exited during evidence capture")
                pids = process_tree(app.pid)
                raw, matches = listeners(pids)
                (OUT / f"listeners-{sample}.txt").write_text(
                    f"Owned PIDs: {sorted(pids)}\n{raw}\nOwned listeners: {matches}\n")
                if matches:
                    raise RuntimeError("App process tree owns TCP/UDP listener")
                time.sleep(1)
            if (OUT / "window.png").stat().st_size < 100:
                raise RuntimeError("Empty screenshot")
            print("PASS: visible app window, startup log, screenshot, no process-tree listener.")
    finally:
        if app is not None and app.poll() is None:
            # Only the process launched above and its children are targeted.
            if sys.platform == "win32":
                subprocess.run(["taskkill", "/PID", str(app.pid), "/T", "/F"], check=True)
                app.wait(timeout=15)
            else:
                app.terminate()
                try:
                    app.wait(timeout=15)
                except subprocess.TimeoutExpired:
                    app.kill()
                    app.wait(timeout=15)


if __name__ == "__main__":
    main()
