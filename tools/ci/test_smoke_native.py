import importlib.util
import json
from pathlib import Path
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("smoke", Path(__file__).with_name("smoke-native.py"))
smoke = importlib.util.module_from_spec(spec)
spec.loader.exec_module(smoke)


class ListenerTests(unittest.TestCase):
    def test_windows_connected_udp_from_native_failure_is_not_a_listener(self):
        # Native Windows artifact from run 49792664713, PID in app tree.
        raw = "  UDP    0.0.0.0:55425          52.123.249.4:443                       6076\n"
        with patch.object(smoke.sys, "platform", "win32"), patch.object(smoke, "run", return_value=raw):
            self.assertEqual(smoke.listeners({6076})[1], [])

    def test_windows_udp_wildcards_and_unknown_peers_still_fail_closed(self):
        for peer in ("*:*", "0.0.0.0:0", "[::]:0", "0.0.0.0:443", "[::]:443", "bad:443", "127.0.0.1:0"):
            raw = f"  UDP 0.0.0.0:55425 {peer} 6076\n"
            with self.subTest(peer=peer), patch.object(smoke.sys, "platform", "win32"), patch.object(smoke, "run", return_value=raw):
                self.assertEqual(smoke.listeners({6076})[1], [raw.strip("\n")])

    def test_windows_connected_ipv6_udp_is_not_a_listener(self):
        raw = "  UDP [::]:55425 [2606:4700:4700::1111]:443 6076\n"
        with patch.object(smoke.sys, "platform", "win32"), patch.object(smoke, "run", return_value=raw):
            self.assertEqual(smoke.listeners({6076})[1], [])

    def test_windows_exact_pid_tcp_listeners_and_udp_bindings(self):
        raw = """  Proto Local Foreign State PID
  TCP 127.0.0.1:3000 0.0.0.0:0 LISTENING 123
  TCP 127.0.0.1:3001 0.0.0.0:0 LISTENING 1234
  TCP 127.0.0.1:3002 127.0.0.1:443 ESTABLISHED 123
  UDP 0.0.0.0:5353 *:* 456
"""
        with patch.object(smoke.sys, "platform", "win32"), patch.object(smoke, "run", return_value=raw):
            _, matches = smoke.listeners({123, 456})
        self.assertEqual(len(matches), 2)
        self.assertIn("3000", matches[0])
        self.assertIn("5353", matches[1])

    def test_mac_empty_socket_list_is_allowed_but_tool_errors_fail(self):
        import subprocess
        with patch.object(smoke.sys, "platform", "darwin"):
            for code, err in ((1, ""), (1, "permission denied"), (2, "failure")):
                result = subprocess.CompletedProcess([], code, stdout="", stderr=err)
                with self.subTest(code=code, err=err), patch.object(smoke.subprocess, "run", return_value=result):
                    if err:
                        with self.assertRaisesRegex(RuntimeError, "lsof failed"):
                            smoke.listeners({123})
                    else:
                        self.assertEqual(smoke.listeners({123})[1], [])

    def test_mac_connected_udp_is_recorded_but_not_a_listener(self):
        import subprocess
        raw = ("WebKit 123 user 9u IPv4 0x1 0t0 UDP 10.0.0.1:55425->52.123.249.4:443\n"
               "WebKit 123 user 10u IPv4 0x2 0t0 UDP *:5353\n"
               "App 123 user 11u IPv4 0x3 0t0 TCP *:3000 (LISTEN)\n")
        result = subprocess.CompletedProcess([], 0, stdout=raw, stderr="")
        with patch.object(smoke.sys, "platform", "darwin"), patch.object(smoke.subprocess, "run", return_value=result):
            self.assertEqual(smoke.listeners({123})[1], raw.splitlines()[1:])
            self.assertEqual(smoke.connections(raw, {123}), raw.splitlines()[:1])

    def test_windows_connections_artifact_excludes_listeners_and_foreign_pids(self):
        raw = ("  UDP 0.0.0.0:55425 52.123.249.4:443 6076\n"
               "  UDP 0.0.0.0:5353 *:* 6076\n"
               "  TCP 10.0.0.1:56645 52.123.249.4:443 ESTABLISHED 6076\n"
               "  TCP 0.0.0.0:3000 0.0.0.0:0 LISTENING 6076\n"
               "  TCP 10.0.0.1:56646 52.123.249.4:443 ESTABLISHED 1234\n")
        with patch.object(smoke.sys, "platform", "win32"):
            self.assertEqual(smoke.connections(raw, {6076}), [raw.splitlines()[0], raw.splitlines()[2]])

    def test_windows_process_evidence_names_only_owned_processes(self):
        raw = json.dumps([
            {"ProcessId": 123, "ParentProcessId": 1, "Name": "parley-desktop.exe"},
            {"ProcessId": 456, "ParentProcessId": 123, "Name": "msedgewebview2.exe"},
            {"ProcessId": 789, "ParentProcessId": 1, "Name": "unrelated.exe"},
        ])
        evidence = []
        with patch.object(smoke.sys, "platform", "win32"), patch.object(smoke, "run", return_value=raw):
            self.assertEqual(smoke.process_tree(123, evidence), {123, 456})
        self.assertEqual(evidence, [
            {"pid": 123, "parent_pid": 1, "name": "parley-desktop.exe"},
            {"pid": 456, "parent_pid": 123, "name": "msedgewebview2.exe"},
        ])

    def test_recursive_process_ownership(self):
        raw = "1 0\n123 1\n456 123\n789 456\n999 1\n"
        with patch.object(smoke.sys, "platform", "darwin"), patch.object(smoke, "run", return_value=raw):
            self.assertEqual(smoke.process_tree(123), {123, 456, 789})
