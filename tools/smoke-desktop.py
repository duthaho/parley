#!/usr/bin/env python3
"""Linux virtual-display smoke only; never substitutes for native OS QA.

Usage: dbus-run-session -- python3 tools/smoke-desktop.py target/release/parley-desktop
Requires Xvfb, D-Bus, xwininfo, ImageMagick import, ss. Saves evidence under output/.
"""
import json
import os
from pathlib import Path
import select
import subprocess
import sys
import time


def stop_owned(process):
    if process.poll() is not None:
        return
    if "MULTICA_CLI_PATH" in os.environ:
        state = json.loads(subprocess.check_output(
            [os.environ["MULTICA_CLI_PATH"], "daemon", "status", "--output", "json"], text=True
        ))
        if process.pid == state.get("pid"):
            raise RuntimeError("Refusing to stop the Multica daemon")
    process.terminate()
    try:
        process.wait(timeout=10)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait(timeout=10)


def main():
    binary = Path(sys.argv[1]).resolve()
    if not binary.is_file():
        raise RuntimeError("Build the desktop binary first")
    output = Path("output/desktop-smoke")
    output.mkdir(parents=True, exist_ok=True)
    read_fd, write_fd = os.pipe()
    xvfb = None
    app = None
    try:
        with (output / "xvfb.log").open("w") as xvfb_log, (output / "app.log").open("w") as app_log:
            xvfb = subprocess.Popen(
                ["Xvfb", "-displayfd", str(write_fd), "-screen", "0", "1024x768x24", "-nolisten", "tcp"],
                pass_fds=(write_fd,), stdout=xvfb_log, stderr=subprocess.STDOUT,
            )
            os.close(write_fd)
            write_fd = None
            if not select.select([read_fd], [], [], 10)[0]:
                raise RuntimeError("Xvfb did not become ready")
            display = os.read(read_fd, 32).decode().strip()
            if not display.isdecimal():
                raise RuntimeError("Invalid Xvfb display")
            env = dict(os.environ, DISPLAY=f":{display}", GDK_BACKEND="x11")
            app = subprocess.Popen([str(binary)], env=env, stdout=app_log, stderr=subprocess.STDOUT)
            deadline = time.monotonic() + 30
            while time.monotonic() < deadline:
                if app.poll() is not None:
                    raise RuntimeError(f"Desktop exited with {app.returncode}; see app.log")
                info = subprocess.run(["xwininfo", "-name", "Parley"], env=env, text=True, capture_output=True)
                if (info.returncode == 0 and "IsViewable" in info.stdout
                        and "event=main_window_ready" in (output / "app.log").read_text()):
                    break
                time.sleep(0.2)
            else:
                raise RuntimeError("No viewable Parley window within 30 seconds")
            (output / "window.txt").write_text(info.stdout)
            time.sleep(2)  # Allow the system webview to paint the blank document.
            if app.poll() is not None:
                raise RuntimeError("Desktop exited before evidence capture")
            subprocess.run(["import", "-display", env["DISPLAY"], "-window", "root", str(output / "window.png")], check=True)
            owned_pids = {app.pid}
            pending = [app.pid]
            while pending:
                process_id = pending.pop()
                children_file = Path(f"/proc/{process_id}/task/{process_id}/children")
                try:
                    children = [int(value) for value in children_file.read_text().split()]
                except FileNotFoundError:
                    continue
                pending.extend(child for child in children if child not in owned_pids)
                owned_pids.update(children)
            sockets = subprocess.check_output(["ss", "-lntup"], text=True)
            (output / "process-tree.json").write_text(json.dumps(sorted(owned_pids)))
            (output / "sockets.txt").write_text(sockets)
            owned_sockets = [line for line in sockets.splitlines() if any(f"pid={pid}," in line for pid in owned_pids)]
            (output / "listeners.txt").write_text("\n".join(owned_sockets) or "No TCP/UDP listener owned by the app process tree.\n")
            if owned_sockets:
                raise RuntimeError("Desktop process opened a listening socket")
            print("PASS: mapped Parley window; screenshot captured; app process tree has no TCP/UDP listener.")
            print("Xvfb only. Native macOS, Windows and Ubuntu desktop evidence remains required.")
    finally:
        try:
            if app is not None:
                stop_owned(app)
        finally:
            if xvfb is not None:
                stop_owned(xvfb)
            os.close(read_fd)
            if write_fd is not None:
                os.close(write_fd)


if __name__ == "__main__":
    main()
