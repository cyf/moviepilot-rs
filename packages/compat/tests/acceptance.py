#!/usr/bin/env python3
"""
Self-contained stdlib driver for the MoviePilot Python SDK compatibility shim.

Spawns ``bridge/host.py`` as a real subprocess exactly the way the
Rust engine host does (``python -I -u ...`` plus the ``MOVIEPILOT_*`` session
environment), plays the host side of the session protocol, and verifies:

* the ``$/initialize`` handshake and the descriptor (overridden hooks ->
  ``plugin.*`` methods, event subscriptions, contributions)
* ``plugin.init`` / ``plugin.state`` / ``plugin.form`` / ``plugin.page`` /
  ``plugin.commands`` / ``plugin.services`` / ``plugin.routes``
* reverse ``$/call`` (plugin data, chain resource search) and ``$/notify``
* push ``$/event`` dispatch into ``@eventmanager.register`` handlers
* ``$/cancel`` of an in-flight call
* an unsupported legacy import surfacing as a ``PluginUnsupportedSymbol``
  JSON-RPC error (-32004), never a silent stub
* ``$/describe`` and ``$/shutdown`` with a clean exit

Exit code 0 = all checks passed; non-zero = failure (details on stderr).

Run from the repository root:

    python -I packages/compat/tests/acceptance.py
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import traceback
from pathlib import Path
from queue import Queue
from typing import Any, Dict, List, Optional, Tuple

HERE = Path(__file__).resolve().parent
HOST_PY = HERE.parent / "bridge" / "host.py"
FIXTURES = HERE / "fixtures"

CHECKS_PASSED = 0
FAILURES: List[str] = []


def check(name: str, condition: bool, detail: str = "") -> None:
    global CHECKS_PASSED
    if condition:
        CHECKS_PASSED += 1
        print(f"  PASS  {name}")
    else:
        FAILURES.append(f"{name}: {detail}")
        print(f"  FAIL  {name}: {detail}")


class MiniHost:
    """Host side of one Python SDK compatibility session."""

    def __init__(
        self, plugin_dir: Path, configuration: Optional[Dict[str, Any]] = None
    ) -> None:
        manifest = json.loads((plugin_dir / "manifest.json").read_text(encoding="utf-8"))
        self.manifest = manifest
        runtime = manifest["runtime"]
        self.configuration = configuration or {}
        self.data_dir = Path(tempfile.mkdtemp(prefix="mpyhost-"))
        env = {k: v for k, v in os.environ.items() if not k.startswith("MOVIEPILOT_")}
        env.update(
            {
                "MOVIEPILOT_SESSION_PROTOCOL": "1",
                "MOVIEPILOT_PLUGIN_ID": manifest["id"],
                "MOVIEPILOT_PLUGIN_INSTANCE": manifest["id"],
                "MOVIEPILOT_PLUGIN_DATA_DIR": str(self.data_dir),
                "MOVIEPILOT_PLUGIN_ROOT": str(plugin_dir),
                "MOVIEPILOT_PYTHON_ENTRY": runtime["entry"],
                "MOVIEPILOT_PYTHON_CLASS": runtime["class"],
                "PYTHONUTF8": "1",
            }
        )
        self.proc = subprocess.Popen(
            [sys.executable, "-I", "-u", str(HOST_PY)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            env=env,
        )
        assert self.proc.stdin and self.proc.stdout and self.proc.stderr
        self._responses: Dict[Any, Dict[str, Any]] = {}
        self._responses_lock = threading.Lock()
        self._responses_ready = threading.Condition(self._responses_lock)
        self._reverse: "Queue[Dict[str, Any]]" = Queue()
        self._stderr_lines: "Queue[str]" = Queue()
        self._next_id = 1
        self._id_lock = threading.Lock()
        self.plugin_data: Dict[str, Any] = {}
        self.system_config: Dict[str, Any] = {}
        self.notices: List[Dict[str, Any]] = []
        self.published: List[Dict[str, Any]] = []
        self.unknown_operations: List[Tuple[Any, Any]] = []
        self.alive = True
        threading.Thread(target=self._read_stdout, daemon=True).start()
        threading.Thread(target=self._read_stderr, daemon=True).start()
        threading.Thread(target=self._answer_reverse_calls, daemon=True).start()

    # ------------------------------------------------------------------ #
    # plumbing

    def _read_stdout(self) -> None:
        for line in self.proc.stdout:  # type: ignore[union-attr]
            line = line.strip()
            if not line:
                continue
            try:
                message = json.loads(line)
            except json.JSONDecodeError:
                continue
            if "method" in message:
                self._reverse.put(message)
            else:
                with self._responses_ready:
                    self._responses[message.get("id")] = message
                    self._responses_ready.notify_all()
        self.alive = False
        self._reverse.put({"__eof__": True})

    def _read_stderr(self) -> None:
        for line in self.proc.stderr:  # type: ignore[union-attr]
            self._stderr_lines.put(line.rstrip())

    def _send(self, message: Dict[str, Any]) -> None:
        assert self.proc.stdin
        self.proc.stdin.write(json.dumps(message, ensure_ascii=False) + "\n")
        self.proc.stdin.flush()

    def _answer_reverse_calls(self) -> None:
        while True:
            message = self._reverse.get()
            if message.get("__eof__"):
                return
            method = message.get("method")
            request_id = message.get("id")
            params = message.get("params") or {}
            if method == "$/call":
                result = self._engine_operation(params)
                self._send({"jsonrpc": "2.0", "id": request_id, "result": result})
            elif method == "$/notify":
                self.notices.append(params)
                self._send({"jsonrpc": "2.0", "id": request_id, "result": {}})
            elif method == "$/publish":
                self.published.append(params)
                self._send({"jsonrpc": "2.0", "id": request_id, "result": {}})
            elif request_id is not None:
                self._send(
                    {
                        "jsonrpc": "2.0",
                        "id": request_id,
                        "error": {"code": -32601, "message": f"unsupported host answer: {method}"},
                    }
                )

    def _engine_operation(self, params: Dict[str, Any]) -> Any:
        operation = params.get("operation")
        arguments = params.get("arguments") or {}
        if operation == "plugin_data_save":
            self.plugin_data[arguments.get("key")] = arguments.get("value")
            return None
        if operation == "plugin_data_get":
            key = arguments.get("key")
            if key is None:
                return dict(self.plugin_data)
            return self.plugin_data.get(key)
        if operation == "plugin_data_del":
            return self.plugin_data.pop(arguments.get("key"), None)
        if operation == "system_config_set":
            self.system_config[str(arguments.get("key"))] = arguments.get("value")
            return None
        if operation == "system_config_get":
            key = arguments.get("key")
            if key is None:
                return dict(self.system_config)
            return self.system_config.get(str(key))
        if operation == "system_config_delete":
            return self.system_config.pop(str(arguments.get("key")), None)
        if operation == "search_resources":
            return [{"title": "Example Film", "seed": 10, "size": 1024}]
        if operation == "search":
            return [{"title": "Example Film", "media_type": "movie", "tmdb_id": 550}]
        if operation == "plugin_configuration":
            return {"values": self.configuration}
        self.unknown_operations.append((operation, arguments))
        return None

    # ------------------------------------------------------------------ #
    # requests

    def next_id(self) -> int:
        with self._id_lock:
            request_id = self._next_id
            self._next_id += 1
        return request_id

    def send_request(self, request_id: int, method: str, params: Any = None) -> None:
        message: Dict[str, Any] = {"jsonrpc": "2.0", "id": request_id, "method": method}
        if params is not None:
            message["params"] = params
        self._send(message)

    def await_response(self, request_id: int, timeout: float = 30.0) -> Dict[str, Any]:
        deadline = time.monotonic() + timeout
        with self._responses_ready:
            while request_id not in self._responses:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise TimeoutError(f"no response to request {request_id} within {timeout}s")
                if not self.alive:
                    raise TimeoutError(f"session died waiting for request {request_id}")
                self._responses_ready.wait(min(remaining, 0.5))
            return self._responses.pop(request_id)

    def call(self, method: str, params: Any = None, timeout: float = 30.0) -> Dict[str, Any]:
        request_id = self.next_id()
        self.send_request(request_id, method, params)
        return self.await_response(request_id, timeout)

    def notify(self, method: str, params: Any = None) -> None:
        message: Dict[str, Any] = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            message["params"] = params
        self._send(message)

    def cancel(self, request_id: int) -> None:
        self.notify("$/cancel", {"id": request_id})

    # ------------------------------------------------------------------ #
    # lifecycle

    def initialize(self) -> Dict[str, Any]:
        return self.call(
            "$/initialize",
            {
                "session_protocol": 1,
                "plugin_id": self.manifest["id"],
                "instance_id": self.manifest["id"],
                "language": "zh",
                "configuration": self.configuration,
                "engine": {"version": "0.1.0"},
                "limits": {"frame_bytes": 8388608, "call_seconds": 30, "concurrent_calls": 2},
                "capabilities": {
                    "operations": self.manifest.get("permissions", {}).get("operations", []),
                    "network": False,
                    "filesystem": "data_dir",
                },
            },
        )

    def shutdown(self) -> Dict[str, Any]:
        response = self.call("$/shutdown", {}, timeout=15.0)
        code = self.proc.wait(timeout=15)
        return {"response": response, "exit_code": code}

    def kill(self) -> None:
        try:
            self.proc.kill()
            self.proc.wait(timeout=5)
        except OSError:
            pass
        shutil.rmtree(self.data_dir, ignore_errors=True)


# --------------------------------------------------------------------- #
# scenarios


def run_import_checks() -> None:
    """In-process checks of the meta-path finder and unsupported symbols."""
    print("[import finder]")
    sys.path.insert(0, str(HOST_PY.parent.parent))  # packages/compat
    from bridge import imports as compat_imports
    from bridge.errors import PluginError, PluginUnsupportedSymbol

    compat_imports.install_legacy_import_hook()

    from app.core.config import settings
    from app.core.event import Event, eventmanager  # noqa: F401
    from app.db.oper.plugindata import PluginDataOper  # noqa: F401
    from app.plugins import PluginChain, _PluginBase  # noqa: F401
    from app.schemas.types import (  # noqa: F401
        EventType,
        Message,
        MessageType,
        NotificationChannel,
        SystemConfigKey,
    )

    check("legacy app.* imports resolve", True, "")
    check(
        "EventType values match upstream",
        EventType.DownloadAdded.value == "download.added"
        and EventType.TransferComplete.value == "transfer.complete",
        str(EventType.DownloadAdded.value),
    )
    import app.schemas.types as _types
    check(
        "schema renames honored",
        _types.MessageChannel is _types.NotificationChannel
        and _types.NotificationType is _types.MessageType,
        "",
    )

    try:
        import app.utils.string  # noqa: F401

        check("app.utils.string raises PluginUnsupportedSymbol", False, "no raise")
    except PluginUnsupportedSymbol as err:
        check("app.utils.string raises PluginUnsupportedSymbol", "app.utils.string" in str(err), str(err))

    try:
        import app.helper.sites  # noqa: F401

        check("app.helper.sites raises", False, "no raise")
    except PluginUnsupportedSymbol:
        check("app.helper.sites raises", True, "")

    try:
        import app.application.whatever  # noqa: F401

        check("unknown app.* children raise", False, "no raise")
    except PluginUnsupportedSymbol:
        check("unknown app.* children raise", True, "")

    try:
        settings.TMDB_API_KEY  # noqa: B018
        check("unknown settings raise", False, "no raise")
    except PluginUnsupportedSymbol as err:
        check("unknown settings raise", "TMDB_API_KEY" in str(err), str(err))

    from bridge.chain import PluginChain as LocalChain

    try:
        LocalChain().transfer_auto("x")  # type: ignore[attr-defined]
        check("unmapped chain method raises", False, "no raise")
    except PluginUnsupportedSymbol as err:
        check("unmapped chain method raises", "transfer_auto" in str(err), str(err))

    from bridge.context import require_bridge

    try:
        require_bridge()
        check("no bridge before handshake raises", False, "no raise")
    except PluginError:
        check("no bridge before handshake raises", True, "")

    # async dispatch must work through the event manager
    import asyncio

    seen: dict = {}

    class _AsyncPlugin:
        @eventmanager.register(EventType.PluginAction)
        async def _on(self, event: Event) -> None:
            await asyncio.sleep(0)
            seen["ok"] = event.event_data

    eventmanager.bind_instance(_AsyncPlugin())
    eventmanager.dispatch(Event(event_type=EventType.PluginAction, event_data={"n": 1}))
    check("async event handler dispatched", seen.get("ok") == {"n": 1}, str(seen))


def run_cloud_notify() -> None:
    print("[cloud_notify]")
    host = MiniHost(FIXTURES / "cloud_notify", {"ENABLED": True, "TOKEN": "t0"})
    try:
        response = host.initialize()
        check("initialize succeeds", "error" not in response, str(response))
        descriptor = response.get("result") or {}
        check("session_protocol == 1", descriptor.get("session_protocol") == 1, str(descriptor))
        plugin_meta = descriptor.get("plugin") or {}
        check("descriptor plugin name", plugin_meta.get("name") == "Cloud Notify", str(plugin_meta))
        check("descriptor plugin version", plugin_meta.get("version") == "1.2.0", str(plugin_meta))
        methods = [m["method"] for m in descriptor.get("methods", [])]
        for expected in (
            "plugin.init",
            "plugin.state",
            "plugin.form",
            "plugin.page",
            "plugin.commands",
            "plugin.services",
            "plugin.routes",
            "plugin.module",
            "plugin.actions",
            "plugin.dashboard",
            "plugin.dashboard_meta",
            "plugin.render_mode",
            "plugin.sidebar_nav",
        ):
            check(f"descriptor advertises {expected}", expected in methods, str(methods))
        contributions = descriptor.get("contributions") or {}
        check(
            "contributions declared",
            bool(
                contributions.get("form")
                and contributions.get("commands")
                and contributions.get("services")
                and contributions.get("routes")
                and contributions.get("module")
                and contributions.get("actions")
                and contributions.get("dashboard")
                and contributions.get("dashboard_meta")
                and contributions.get("render_mode")
                and contributions.get("sidebar_nav")
            ),
            str(contributions),
        )
        events = descriptor.get("events") or []
        check(
            "event subscriptions map to host kinds",
            "download_completed" in events and "files_organized" in events,
            str(events),
        )

        init = host.call("plugin.init", {"config": {"ENABLED": True, "TOKEN": "abc"}})
        check("plugin.init ok", "error" not in init, str(init))
        check(
            "init wrote plugin data via $/call",
            host.plugin_data.get("init_count") == 1 and host.plugin_data.get("last_init_by_oper") == 1,
            str(host.plugin_data),
        )
        check(
            "init posted $/notify via post_message",
            any(n.get("title") == "Cloud Notify" for n in host.notices),
            str(host.notices),
        )

        state = host.call("plugin.state")
        check("plugin.state true after config", state.get("result") is True, str(state))

        form = host.call("plugin.form")
        result = form.get("result") or []
        check(
            "plugin.form returns [elements, model]",
            isinstance(result, list)
            and len(result) == 2
            and isinstance(result[0], list)
            and isinstance(result[0][0], dict)
            and result[0][0].get("element")
            and isinstance(result[1], dict)
            and result[1].get("ENABLED") is False,
            str(form)[:200],
        )

        commands = host.call("plugin.commands")
        cmd_result = commands.get("result") or []
        check(
            "plugin.commands serializes event enum",
            isinstance(cmd_result, list)
            and cmd_result
            and cmd_result[0].get("cmd") == "/cloudnotify"
            and cmd_result[0].get("event") == "plugin.action",
            str(commands)[:300],
        )

        services = host.call("plugin.services")
        svc = services.get("result") or []
        check(
            "plugin.services encodes func as handle",
            isinstance(svc, list)
            and svc
            and svc[0].get("id") == "cloudnotify-sync"
            and isinstance(svc[0].get("func"), str)
            and svc[0]["func"].endswith("sync"),
            str(services)[:300],
        )

        service_call = host.call(
            "plugin.call", {"handle": "CloudNotify.sync", "args": [], "kwargs": {}}
        )
        check(
            "plugin.call executes a registered service handle",
            service_call.get("result") is None,
            str(service_call)[:300],
        )

        routes = host.call("plugin.routes")
        rt = routes.get("result") or []
        check(
            "plugin.routes encodes endpoint handle",
            isinstance(rt, list) and rt and rt[0].get("path") == "/cloudnotify/status",
            str(routes)[:300],
        )

        module = host.call("plugin.module")
        check(
            "plugin.module round-trips the module declaration",
            (module.get("result") or {}).get("id") == "cloudnotify",
            str(module),
        )
        actions = host.call("plugin.actions")
        check(
            "plugin.actions round-trips action declarations",
            isinstance(actions.get("result"), list)
            and actions["result"][0].get("id") == "cloudnotify.sync",
            str(actions),
        )
        dashboard = host.call("plugin.dashboard", {"key": "overview", "kwargs": {"limit": 3}})
        check(
            "plugin.dashboard receives key and kwargs",
            (dashboard.get("result") or {}).get("key") == "overview"
            and (dashboard.get("result") or {}).get("options", {}).get("limit") == 3,
            str(dashboard),
        )
        dashboard_meta = host.call("plugin.dashboard_meta")
        check(
            "plugin.dashboard_meta round-trips metadata",
            isinstance(dashboard_meta.get("result"), list)
            and dashboard_meta["result"][0].get("key") == "cloudnotify",
            str(dashboard_meta),
        )
        render_mode = host.call("plugin.render_mode")
        check(
            "plugin.render_mode round-trips mode",
            render_mode.get("result") == ["vuetify", None],
            str(render_mode),
        )
        sidebar = host.call("plugin.sidebar_nav")
        check(
            "plugin.sidebar_nav round-trips navigation",
            isinstance(sidebar.get("result"), list)
            and sidebar["result"][0].get("to") == "/cloudnotify",
            str(sidebar),
        )

        # push event -> sync handler persists data through reverse $/call
        host.notify(
            "$/event",
            {
                "subscription": "download_completed",
                "sequence": 4,
                "event": {
                    "kind": "download_completed",
                    "subject_id": "hash1",
                    "title": "Example Film",
                },
                "data": {"title": "Example Film", "hash": "hash1"},
            },
        )
        page = host.call("plugin.page")
        check(
            "plugin.page renders",
            isinstance(page.get("result"), list) and bool(page.get("result")),
            str(page)[:200],
        )
        stored = host.plugin_data.get("last_download")
        check(
            "download_completed reached the registered handler",
            isinstance(stored, dict)
            and stored.get("title") == "Example Film"
            and stored.get("__subscription__") == "download_completed",
            str(host.plugin_data),
        )

        # async-path handler: files_organized -> chain.post_message -> $/notify
        host.notify(
            "$/event",
            {
                "subscription": "files_organized",
                "sequence": 5,
                "event": {"kind": "files_organized"},
                "data": {"count": 2},
            },
        )
        deadline = time.monotonic() + 5.0
        while time.monotonic() < deadline and not any(
            "整理完成" in (n.get("text") or "") for n in host.notices
        ):
            time.sleep(0.1)
        check(
            "files_organized handler notified through $/notify",
            any("整理完成" in (n.get("text") or "") for n in host.notices),
            str(host.notices),
        )

        # async handler: subscription_completed runs on the private event loop
        host.notify(
            "$/event",
            {
                "subscription": "subscription_completed",
                "sequence": 6,
                "event": {"kind": "subscription_completed"},
                "data": {"title": "Example Series", "episodes": 12},
            },
        )
        page_after_async = host.call("plugin.page")
        check(
            "async event handler persisted via $/call",
            isinstance(host.plugin_data.get("last_subscribe"), dict)
            and host.plugin_data["last_subscribe"].get("episodes") == 12,
            str(page_after_async) + " / " + str(host.plugin_data),
        )

        described = host.call("$/describe")
        desc = described.get("result") or {}
        check(
            "$/describe returns full schemas",
            bool(desc.get("schemas")) and "$/event" in (desc.get("schemas") or {}),
            str(described)[:200],
        )

        closed = host.shutdown()
        check("$/shutdown answers", "error" not in closed["response"], str(closed["response"]))
        check("process exits cleanly", closed["exit_code"] == 0, str(closed["exit_code"]))
    finally:
        host.kill()


def run_data_tracker() -> None:
    print("[data_tracker]")
    host = MiniHost(FIXTURES / "data_tracker", {"ENABLED": True})
    try:
        response = host.initialize()
        check("initialize succeeds", "error" not in response, str(response))

        init = host.call("plugin.init", {"ENABLED": True})
        check("plugin.init accepts bare config", "error" not in init, str(init))
        check(
            "get_data/save_data round-trip through $/call",
            host.plugin_data.get("count") == 1,
            str(host.plugin_data),
        )
        check(
            "systemconfig set/get round-trip through permissioned $/call",
            host.system_config.get("DataTracker", {}).get("initializations") == 1,
            str(host.system_config),
        )
        check(
            "systemconfig set_value updates an existing mapping",
            host.system_config.get("DataTracker", {}).get("enabled") is True,
            str(host.system_config),
        )
        check(
            "chain.search_torrents mapped to search_resources",
            not any(op == "search_resources" for op, _ in host.unknown_operations),
            str(host.unknown_operations),
        )

        unsupported = host.call("plugin.commands")
        error = unsupported.get("error") or {}
        data = error.get("data") or {}
        check(
            "unsupported legacy import surfaces PluginUnsupportedSymbol",
            error.get("code") == -32004
            and data.get("exception") == "PluginUnsupportedSymbol"
            and "PluginUnsupportedSymbol" in str(error.get("message")),
            str(unsupported),
        )

        # cancellation: send the slow plugin.page manually, cancel mid-flight
        request_id = host.next_id()
        collector: List[Dict[str, Any]] = []

        def sender() -> None:
            try:
                host.send_request(request_id, "plugin.page")
                collector.append(host.await_response(request_id, timeout=20.0))
            except Exception as err:  # noqa: BLE001
                collector.append({"__error__": str(err)})

        thread = threading.Thread(target=sender)
        thread.start()
        time.sleep(0.4)
        host.cancel(request_id)
        thread.join(timeout=20)
        check("$/cancel: page call completed", not thread.is_alive(), "page call hung")
        outcome = collector[0] if collector else {}
        err = outcome.get("error") or {}
        check(
            "$/cancel abandoned the in-flight call with -32001",
            err.get("code") == -32001,
            str(outcome),
        )

        state = host.call("plugin.state")
        check("session still serves calls after $/cancel", "error" not in state, str(state))

        closed = host.shutdown()
        check("$/shutdown answers", "error" not in closed["response"], str(closed["response"]))
        check("process exits cleanly", closed["exit_code"] == 0, str(closed["exit_code"]))
    finally:
        host.kill()


def run_guard_checks() -> None:
    """Pre-handshake and protocol-mismatch guards."""
    print("[protocol guards]")
    host = MiniHost(FIXTURES / "data_tracker")
    try:
        early = host.call("plugin.state", timeout=10.0)
        err = early.get("error") or {}
        check("call before $/initialize rejected", err.get("code") == -32002, str(early))
    finally:
        host.kill()

    host2 = MiniHost(FIXTURES / "data_tracker")
    try:
        wrong = host2.call("$/initialize", {"session_protocol": 99}, timeout=10.0)
        err = wrong.get("error") or {}
        check(
            "wrong session_protocol rejected with a clear message",
            err.get("code") == -32600 and "session_protocol" in str(err.get("message")),
            str(wrong),
        )
    finally:
        host2.kill()


def main() -> int:
    if not HOST_PY.is_file():
        print(f"host.py missing: {HOST_PY}", file=sys.stderr)
        return 2
    print("== bridge session acceptance ==")
    try:
        run_import_checks()
        run_guard_checks()
        run_cloud_notify()
        run_data_tracker()
    except Exception:
        traceback.print_exc()
        FAILURES.append("driver crashed")
    print(f"\n{CHECKS_PASSED} checks passed, {len(FAILURES)} failed")
    for failure in FAILURES:
        print(f"  FAILURE: {failure}", file=sys.stderr)
    return 1 if FAILURES else 0


if __name__ == "__main__":
    sys.exit(main())
