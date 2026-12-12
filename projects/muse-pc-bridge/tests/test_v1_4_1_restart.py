"""V1.4.1 tests: the avatar window's "Restart bridge" menu item.

Found live by the owner on 2026-12-11: the own-form right-click
menu offered only "Stop bridge" (the kill switch), so recovering a
wedged agent meant stopping the whole bridge and relaunching the
GUI by hand. The fix: a Restart item that stops only the agent
child (Supervisor.restart_agent) and lets the supervisor loop
bring it back — window up, supervisor alive, _stop unset.

Exercised headlessly here:
- the real Supervisor loop cycling its child on restart_agent(),
  with the fake HTTP agent from the boot-core tests;
- AvatarWindow.restart() semantics on a window built WITHOUT
  __init__ (no Tk, no display): it must call restart_agent and
  must NOT destroy the window or mark it stopped.

The menu item itself — its presence in the real right-click menu
on the owner's desktop — is owner-PC verification, listed in
docs/TEST_PLAN.md; nothing here claims it.
"""

from __future__ import annotations

import json
import socket
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path

PROJECT_DIR = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(PROJECT_DIR / "agent"))

import supervisor as supervisor_mod  # noqa: E402
import supervisor_gui  # noqa: E402

GOOD_AGENT = '''
import json, sys
from http.server import BaseHTTPRequestHandler, HTTPServer
cfg_path = sys.argv[sys.argv.index("--config") + 1]
cfg = json.loads(open(cfg_path, encoding="utf-8").read())
class H(BaseHTTPRequestHandler):
    def do_GET(self):
        body = b"{\\"agent\\": \\"muse-pc-bridge\\", \\"jobs_running\\": 0, \\"sessions_open\\": 0, \\"processes_alive\\": 0}"
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, *a):
        pass
HTTPServer(("127.0.0.1", int(cfg["port"])), H).serve_forever()
'''


def free_port() -> int:
    sock = socket.socket()
    sock.bind(("127.0.0.1", 0))
    port = sock.getsockname()[1]
    sock.close()
    return port


def read_status(state: Path) -> dict | None:
    path = state / "supervisor-status.json"
    if not path.exists():
        return None
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except json.JSONDecodeError:
        return None


class SupervisorRestartTests(unittest.TestCase):
    def make_running_supervisor(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        install = root / "install"
        (install / "agent").mkdir(parents=True)
        (install / "agent" / "bridge_agent.py").write_text(
            GOOD_AGENT, encoding="utf-8")
        state = root / "state"
        state.mkdir()
        config = root / "config.json"
        config.write_text(json.dumps({
            "host": "127.0.0.1", "port": free_port(), "token": "x",
            "state_dir": str(state)}), encoding="utf-8")
        sup = supervisor_mod.Supervisor(
            install, config, state, restart_base_delay=0.2,
            restart_max_delay=1.0, health_timeout_s=4.0,
            health_interval_s=0.2)
        thread = threading.Thread(target=sup.run, daemon=True)
        thread.start()
        deadline = time.time() + 20
        while time.time() < deadline:
            status = read_status(state)
            if status and status.get("state") == "running" \
                    and status.get("agent_pid"):
                return sup, thread, state, status["agent_pid"]
            time.sleep(0.1)
        sup.stop()
        thread.join(timeout=15)
        self.fail("supervisor never reached running")

    def test_restart_agent_cycles_child_and_supervisor_survives(self):
        sup, thread, state, first_pid = self.make_running_supervisor()
        try:
            sup.restart_agent()
            deadline = time.time() + 20
            new_pid = None
            while time.time() < deadline:
                status = read_status(state)
                if status and status.get("state") == "running" \
                        and status.get("agent_pid") \
                        and status["agent_pid"] != first_pid:
                    new_pid = status["agent_pid"]
                    break
                time.sleep(0.1)
            self.assertIsNotNone(
                new_pid, "agent never came back with a new pid")
            self.assertTrue(thread.is_alive(),
                            "supervisor loop died on a restart")
            self.assertFalse(sup._stop)
            self.assertGreaterEqual(sup.restarts, 1)
        finally:
            sup.stop()
            thread.join(timeout=15)
        status = read_status(state)
        self.assertEqual(status["state"], "stopped")

    def test_restart_agent_without_a_child_is_a_noop(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        install = root / "install"
        (install / "agent").mkdir(parents=True)
        state = root / "state"
        state.mkdir()
        config = root / "config.json"
        config.write_text(json.dumps({
            "host": "127.0.0.1", "port": free_port(), "token": "x",
            "state_dir": str(state)}), encoding="utf-8")
        sup = supervisor_mod.Supervisor(install, config, state)
        sup.restart_agent()  # must not raise, must not stop anything
        self.assertFalse(sup._stop)
        self.assertIsNone(sup._child)


class _RecordingSupervisor:
    def __init__(self):
        self.restart_calls = 0

    def restart_agent(self):
        self.restart_calls += 1


class _RecordingRoot:
    def __init__(self):
        self.destroy_calls = 0

    def destroy(self):
        self.destroy_calls += 1


def bare_window(supervisor):
    """An AvatarWindow without __init__: no Tk, no display. Only
    the fields restart() touches are set."""
    window = supervisor_gui.AvatarWindow.__new__(
        supervisor_gui.AvatarWindow)
    window._stopped = False
    window.supervisor = supervisor
    window.root = _RecordingRoot()
    return window


class GuiRestartTests(unittest.TestCase):
    def test_restart_cycles_supervisor_without_destroying_window(self):
        sup = _RecordingSupervisor()
        window = bare_window(sup)
        window.restart()
        self.assertEqual(sup.restart_calls, 1)
        self.assertEqual(window.root.destroy_calls, 0)
        self.assertFalse(window._stopped)

    def test_restart_ignored_once_window_stopped(self):
        sup = _RecordingSupervisor()
        window = bare_window(sup)
        window._stopped = True
        window.restart()
        self.assertEqual(sup.restart_calls, 0)

    def test_restart_ignored_in_attach_mode(self):
        # Attach mode: supervisor is None (a core owns the agent);
        # restart() must be a safe no-op — the menu offers no
        # Restart item there in the first place.
        window = bare_window(None)
        window.restart()
        self.assertEqual(window.root.destroy_calls, 0)
        self.assertFalse(window._stopped)


if __name__ == "__main__":
    unittest.main()
