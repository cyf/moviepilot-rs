#!/usr/bin/env python3
"""
Session process for the Python SDK compatibility layer (``bridge``).

The engine host spawns exactly this file with ``python -I -u`` and the
session environment (``MOVIEPILOT_SESSION_PROTOCOL``,
``MOVIEPILOT_PLUGIN_ID``, ``MOVIEPILOT_PLUGIN_INSTANCE``,
``MOVIEPILOT_PLUGIN_DATA_DIR``, ``MOVIEPILOT_PLUGIN_ROOT``,
``MOVIEPILOT_PYTHON_ENTRY``, ``MOVIEPILOT_PYTHON_CLASS``). It speaks
newline-delimited JSON-RPC 2.0 over stdin/stdout:

* ``$/initialize`` binds the session context, installs the legacy import
  finder, imports the plugin package, constructs the manifest class and
  answers with the descriptor (overridden hooks mapped to ``plugin.*``
  methods).
* ``plugin.init`` / ``plugin.state`` / ``plugin.form`` / ``plugin.page`` /
  ``plugin.routes`` / ``plugin.commands`` / ``plugin.services`` and the
  module/action/dashboard contribution methods invoke the corresponding
  hooks (``init_plugin``, ``get_state``, ``get_form``, ``get_page``,
  ``get_api``, ``get_command``, ``get_service``, ``get_module``,
  ``get_actions``, ``get_dashboard`` and related metadata hooks).
* ``$/describe`` returns the same descriptor plus full method schemas.
* ``$/shutdown`` calls ``stop_service()`` then ``close()`` and exits.
* ``$/cancel`` with ``{"id": ...}`` abandons an in-flight call; a late result
  is discarded and a cancellation error is answered. Cooperative plugins can
  poll ``_PluginBase.is_call_cancelled()``.
* ``$/event`` notifications are dispatched to handlers recorded by
  ``@eventmanager.register``; subscription names (``download_completed`` and
  friends) map onto ``EventType`` values.
* ``$/call`` / ``$/notify`` / ``$/publish`` are the plugin's reverse calls
  into engine services. The reader thread is separate from dispatch, so
  reverse calls resolve while a ``plugin.*`` call is still running.

Run standalone for debugging: ``python -I -u bridge/host.py`` and
feed frames on stdin.
"""

from __future__ import annotations

import importlib.util
import inspect
import itertools
import json
import os
import queue
import sys
import threading
import traceback
from dataclasses import fields, is_dataclass
from enum import Enum
from pathlib import Path
from concurrent.futures import ThreadPoolExecutor
from typing import Any, Callable, Dict, List, Optional, Set

# -I keeps the script directory out of sys.path; make the package importable
# before any sibling import happens.
_PACKAGE_PARENT = str(Path(__file__).resolve().parent.parent)
if _PACKAGE_PARENT not in sys.path:
    sys.path.insert(0, _PACKAGE_PARENT)

from bridge import imports as compat_imports  # noqa: E402
from bridge.context import (  # noqa: E402
    SessionContext,
    bind_context,
    bind_host_bridge,
    install_cancel_probe,
)
from bridge.errors import (  # noqa: E402
    PluginCancelledError,
    PluginError,
    PluginHostError,
    PluginProtocolError,
    PluginUnsupportedSymbol,
)
from bridge.events import Event, eventmanager  # noqa: E402
from bridge.log import get_logger  # noqa: E402
from bridge.mediaserver import WebhookEventInfo  # noqa: E402
from bridge.base import _PluginBase  # noqa: E402
from bridge.schemas import (  # noqa: E402
    EVENT_SUBSCRIPTION_ALIASES,
    EventType,
)

__all__ = ["Transport", "PluginSession", "main", "SESSION_PROTOCOL", "HOOK_METHODS"]

#: Wire version of the engine session protocol implemented by this bridge.
SESSION_PROTOCOL = 1

_DEFAULT_FRAME_BYTES = 8 * 1024 * 1024

# JSON-RPC error codes used by this bridge.
_CODE_INTERNAL = -32603
_CODE_INVALID_REQUEST = -32600
_CODE_METHOD_NOT_FOUND = -32601
_CODE_CANCELLED = -32001
_CODE_NOT_READY = -32002
_CODE_UNSUPPORTED = -32004

_logger = get_logger("host")

#: ``plugin.*`` method -> hook name.
HOOK_METHODS: Dict[str, str] = {
    "plugin.init": "init_plugin",
    "plugin.state": "get_state",
    "plugin.form": "get_form",
    "plugin.page": "get_page",
    "plugin.routes": "get_api",
    "plugin.commands": "get_command",
    "plugin.services": "get_service",
    "plugin.module": "get_module",
    "plugin.actions": "get_actions",
    "plugin.dashboard": "get_dashboard",
    "plugin.dashboard_meta": "get_dashboard_meta",
    "plugin.render_mode": "get_render_mode",
    "plugin.sidebar_nav": "get_sidebar_nav",
}

# A session can ask the bridge to execute a callable that a legacy hook
# returned as a dotted handle (for example ``CloudNotify.sync``).  These
# handles are intentionally resolved against the instantiated plugin only;
# arbitrary imports or module-level callables never cross the boundary.
CALL_METHOD = "plugin.call"
EVENT_METHOD = "plugin.event"

_INPUT_SCHEMA: Dict[str, Any] = {"type": "object"}
_OUTPUT_SCHEMAS: Dict[str, Dict[str, Any]] = {
    "plugin.init": {"type": "null"},
    "plugin.state": {"type": "boolean"},
    "plugin.form": {
        "type": "array",
        "description": "[elements, model] pair from get_form()",
        "items": {},
        "minItems": 2,
        "maxItems": 2,
    },
    "plugin.page": {"type": ["array", "null"]},
    "plugin.routes": {"type": ["array", "null"]},
    "plugin.commands": {"type": ["array", "null"]},
    "plugin.services": {"type": ["array", "null"]},
    "plugin.module": {"type": ["object", "null"]},
    "plugin.actions": {"type": ["array", "null"]},
    "plugin.dashboard": {"type": ["array", "object", "null"]},
    "plugin.dashboard_meta": {"type": ["array", "null"]},
    "plugin.render_mode": {"type": ["array", "null"]},
    "plugin.sidebar_nav": {"type": ["array", "null"]},
    CALL_METHOD: {"type": ["object", "array", "null"]},
    EVENT_METHOD: {"type": "null"},
    "$/describe": {"type": "object"},
    "$/shutdown": {"type": "object"},
}


def _callable_handle(func: Any) -> str:
    """Encode a callable as a dotted handle the host can reference by name."""
    self_obj = getattr(func, "__self__", None)
    name = getattr(func, "__name__", None)
    if self_obj is not None and name:
        owner = getattr(self_obj, "__name__", None) or type(self_obj).__name__
        return f"{owner}.{name}"
    if name:
        return f"{getattr(func, '__module__', '')}.{getattr(func, '__qualname__', name)}"
    return str(func)


def _encode_plain(obj: Any) -> Any:
    """
    Serialize return values JSON-safely, never silently lossy.

    Used as the ``json.dumps`` ``default`` hook and recursively for
    containers: enums become their values, callables become dotted handles,
    dataclasses/exceptions become objects, paths/bytes become strings.
    Anything else raises ``TypeError`` so the host sees a serialization
    error instead of a mangled payload.
    """
    if obj is None or isinstance(obj, (bool, int, float, str)):
        return obj
    if isinstance(obj, Enum):
        return _encode_plain(obj.value)
    if isinstance(obj, Path):
        return str(obj)
    if isinstance(obj, bytes):
        return obj.decode("utf-8", errors="replace")
    if callable(obj):
        return _callable_handle(obj)
    if isinstance(obj, BaseException):
        return {"exception": type(obj).__name__, "message": str(obj)}
    if is_dataclass(obj) and not isinstance(obj, type):
        return {f.name: _encode_plain(getattr(obj, f.name)) for f in fields(obj)}
    if isinstance(obj, dict):
        return {
            (k if isinstance(k, str) else str(_encode_plain(k))): _encode_plain(v)
            for k, v in obj.items()
        }
    if isinstance(obj, (list, tuple, set, frozenset)):
        return [_encode_plain(v) for v in obj]
    raise TypeError(f"cannot serialize {type(obj).__module__}.{type(obj).__name__}")


def _dumps(message: Dict[str, Any]) -> str:
    # Pre-encode the whole frame so enum dict keys are stringified too.
    return json.dumps(_encode_plain(message), ensure_ascii=False)


class _Waiter:
    """One-shot landing spot for a reverse-call response."""

    __slots__ = ("event", "message")

    def __init__(self) -> None:
        self.event = threading.Event()
        self.message: Optional[Dict[str, Any]] = None


class Transport:
    """Newline-delimited JSON-RPC 2.0 transport over the session stdio."""

    def __init__(
        self,
        stdin: Any = None,
        stdout: Any = None,
        max_frame_bytes: int = _DEFAULT_FRAME_BYTES,
    ) -> None:
        self.max_frame_bytes = max_frame_bytes
        self._stdin = stdin if stdin is not None else sys.stdin
        self._stdout = stdout if stdout is not None else sys.stdout
        for stream in (self._stdin, self._stdout):
            try:
                stream.reconfigure(encoding="utf-8", newline="\n")  # type: ignore[union-attr]
            except (AttributeError, ValueError):
                pass
        self._write_lock = threading.Lock()
        self._pending: Dict[Any, _Waiter] = {}
        self._pending_lock = threading.Lock()
        self.inbox: "queue.Queue[Dict[str, Any]]" = queue.Queue()
        self._reverse_ids = itertools.count(1)
        self._reader: Optional[threading.Thread] = None
        self._closing = threading.Event()

    # ------------------------------------------------------------------ #

    def start_reader(self) -> None:
        """Start the background reader that never blocks on plugin code."""
        if self._reader is not None:
            return
        self._reader = threading.Thread(target=self._read_loop, name="session-reader", daemon=True)
        self._reader.start()

    def close(self) -> None:
        self._closing.set()

    def _read_loop(self) -> None:
        while not self._closing.is_set():
            try:
                line = self._stdin.readline()
            except (OSError, ValueError):
                break
            if line == "":
                break
            if len(line.encode("utf-8", errors="replace")) > self.max_frame_bytes:
                self._fail(
                    PluginProtocolError("frame exceeds the negotiated limit; closing the session")
                )
                return
            line = line.strip()
            if not line:
                continue
            try:
                message = json.loads(line)
            except json.JSONDecodeError as err:
                _logger.error("malformed frame dropped: %s", err)
                continue
            if not isinstance(message, dict):
                _logger.error("non-object frame dropped: %.120r", message)
                continue
            self._route(message)
        self._closing.set()
        self.inbox.put({"__eof__": True})

    def _route(self, message: Dict[str, Any]) -> None:
        if "method" in message:
            self.inbox.put(message)
            return
        request_id = message.get("id")
        if request_id is None:
            _logger.error("frame with neither method nor id dropped")
            return
        with self._pending_lock:
            waiter = self._pending.get(request_id)
        if waiter is None:
            _logger.error("response for unknown request id %r dropped", request_id)
            return
        waiter.message = message
        waiter.event.set()

    def _fail(self, error: PluginError) -> None:
        _logger.error("%s", error)
        self._closing.set()
        self.inbox.put({"__error__": str(error)})

    # ------------------------------------------------------------------ #

    def write(self, message: Dict[str, Any]) -> None:
        """Write one JSON frame; plugin code must not touch stdout itself."""
        payload = _dumps(message) + "\n"
        with self._write_lock:
            self._stdout.write(payload)
            self._stdout.flush()

    def respond(self, request_id: Any, result: Any) -> None:
        self.write({"jsonrpc": "2.0", "id": request_id, "result": result})

    def respond_error(
        self,
        request_id: Any,
        code: int,
        message: str,
        data: Optional[Dict[str, Any]] = None,
    ) -> None:
        error: Dict[str, Any] = {"code": code, "message": message}
        if data:
            error["data"] = data
        self.write({"jsonrpc": "2.0", "id": request_id, "error": error})

    # ------------------------------------------------------------------ #

    def _request(self, method: str, params: Dict[str, Any], timeout: float) -> Any:
        request_id = next(self._reverse_ids)
        waiter = _Waiter()
        with self._pending_lock:
            self._pending[request_id] = waiter
        try:
            self.write({"jsonrpc": "2.0", "id": request_id, "method": method, "params": params})
            if not waiter.event.wait(timeout):
                raise PluginHostError(method, None, "reverse call timed out")
            message = waiter.message or {}
        finally:
            with self._pending_lock:
                self._pending.pop(request_id, None)
        if "error" in message:
            err = message.get("error") or {}
            raise PluginHostError(
                str(params.get("operation", method)),
                err.get("code"),
                str(err.get("message", "host error")),
            )
        return message.get("result")

    def call(self, operation: str, arguments: Optional[Dict[str, Any]] = None) -> Any:
        """Reverse ``$/call``; returns the operation result payload."""
        from bridge.context import get_context

        timeout = 30.0
        context = get_context()
        if context is not None:
            timeout = max(context.call_seconds, 5.0) + 15.0
        return self._request(
            "$/call", {"operation": operation, "arguments": _encode_plain(arguments or {})}, timeout
        )

    def notify(
        self,
        title: str,
        text: str,
        channel: Optional[str] = None,
        extra: Optional[Dict[str, Any]] = None,
    ) -> Any:
        """Reverse ``$/notify`` for a user notification."""
        params: Dict[str, Any] = {"title": title, "text": text}
        if channel:
            params["channel"] = channel
        if extra:
            params["data"] = _encode_plain(extra)
        return self._request("$/notify", params, 30.0)

    def publish(self, event: str, data: Optional[Dict[str, Any]] = None) -> Any:
        """Reverse ``$/publish`` for a plugin-defined event."""
        return self._request("$/publish", {"event": event, "data": _encode_plain(data or {})}, 30.0)


class PluginSession:
    """One hosted plugin: handshake, hook dispatch, events and cancellation."""

    def __init__(self, transport: Transport) -> None:
        self._transport = transport
        self._context: Optional[SessionContext] = None
        self._plugin: Optional[_PluginBase] = None
        self._descriptor: Optional[Dict[str, Any]] = None
        self._executor: Optional[ThreadPoolExecutor] = None
        self._inflight: Dict[Any, Dict[str, Any]] = {}
        self._inflight_lock = threading.Lock()
        self._callable_handles: Set[str] = set()
        self._handles_lock = threading.Lock()
        self._shutting_down = threading.Event()

    # ------------------------------------------------------------------ #
    # main loop

    def serve_forever(self) -> int:
        """Run the session until shutdown/EOF; ``$/shutdown`` exits 0."""
        self._transport.start_reader()
        initialize = self._await_initialize()
        if initialize is None:
            return 1
        params = initialize.get("params") or {}
        protocol = params.get("session_protocol")
        if protocol != SESSION_PROTOCOL:
            self._transport.respond_error(
                initialize.get("id"),
                _CODE_INVALID_REQUEST,
                f"unsupported session_protocol {protocol!r}; "
                f"this compatibility host implements session_protocol {SESSION_PROTOCOL}",
            )
            return 1
        context = _build_context(params)
        self._context = context
        bind_context(context)
        bind_host_bridge(self._transport)
        self._transport.max_frame_bytes = int(
            (context.limits.get("frame_bytes") or _DEFAULT_FRAME_BYTES)
        )
        try:
            self._load_plugin(params)
        except Exception as err:  # noqa: BLE001 - report and reject the session
            _logger.error("plugin load failed: %s\n%s", err, traceback.format_exc())
            self._transport.respond_error(
                initialize.get("id"),
                _CODE_INTERNAL,
                f"load_failed: {err}",
                {"exception": type(err).__name__},
            )
            return 1
        self._descriptor = self._build_descriptor()
        self._transport.respond(initialize.get("id"), self._descriptor)
        workers = int(context.limits.get("concurrent_calls") or 2)
        self._executor = ThreadPoolExecutor(
            max_workers=max(1, workers), thread_name_prefix="plugin-call"
        )
        return self._event_loop()

    def _await_initialize(self) -> Optional[Dict[str, Any]]:
        """Read frames until ``$/initialize``; anything earlier is rejected."""
        while True:
            message = self._transport.inbox.get()
            if message.get("__eof__") or message.get("__error__"):
                return None
            if message.get("method") == "$/initialize":
                return message
            request_id = message.get("id")
            if request_id is not None:
                self._transport.respond_error(
                    request_id, _CODE_NOT_READY, "session is not initialized yet"
                )

    def _event_loop(self) -> int:
        while True:
            message = self._transport.inbox.get()
            if message.get("__eof__"):
                return 0
            if message.get("__shutdown__"):
                return 0
            if message.get("__error__"):
                _logger.error("transport error: %s", message["__error__"])
                return 1
            method = message.get("method")
            if method == "$/event":
                self._handle_event(message.get("params") or {})
                continue
            if method == "$/cancel":
                self._handle_cancel(message.get("params") or {})
                continue
            if method is None or message.get("id") is None:
                continue  # responses are resolved by the reader; ignore others
            request_id = message["id"]
            if self._shutting_down.is_set() and method not in ("$/shutdown", "$/describe"):
                self._transport.respond_error(
                    request_id, _CODE_INTERNAL, "session is shutting down"
                )
                continue
            if method in HOOK_METHODS or method in (CALL_METHOD, EVENT_METHOD, "$/describe", "$/shutdown"):
                assert self._executor is not None
                self._executor.submit(self._safe_dispatch, request_id, method, message)
            else:
                self._transport.respond_error(
                    request_id, _CODE_METHOD_NOT_FOUND, f"unknown method: {method}"
                )

    # ------------------------------------------------------------------ #
    # plugin loading

    def _load_plugin(self, params: Dict[str, Any]) -> None:
        runtime = params.get("runtime") or {}
        root = _first_present(
            params.get("root"), runtime.get("root"), os.environ.get("MOVIEPILOT_PLUGIN_ROOT")
        )
        entry = _first_present(
            params.get("entry"),
            runtime.get("entry"),
            os.environ.get("MOVIEPILOT_PYTHON_ENTRY"),
            "__init__.py",
        )
        class_name = _first_present(
            params.get("class"), runtime.get("class"), os.environ.get("MOVIEPILOT_PYTHON_CLASS")
        )
        if not root:
            raise PluginProtocolError(
                "no plugin package: set MOVIEPILOT_PLUGIN_ROOT (or pass params.root)"
            )
        root_path = Path(str(root)).resolve()
        entry_path = root_path / str(entry)
        if not entry_path.is_file():
            raise PluginProtocolError(f"plugin entry not found: {entry_path}")

        finder = compat_imports.install_legacy_import_hook()
        package = root_path.name
        finder.configure_plugin_package(str(root_path), package, str(entry))

        module_name = f"app.plugins.{package}"
        is_package = Path(str(entry)).name == "__init__.py"
        spec = importlib.util.spec_from_file_location(
            module_name,
            str(entry_path),
            submodule_search_locations=[str(root_path)] if is_package else None,
        )
        if spec is None or spec.loader is None:
            raise PluginProtocolError(f"cannot build import spec for {entry_path}")
        module = importlib.util.module_from_spec(spec)
        sys.modules[module_name] = module
        try:
            spec.loader.exec_module(module)
        except Exception:
            sys.modules.pop(module_name, None)
            raise
        self._plugin = _instantiate(module, class_name)
        eventmanager.bind_instance(self._plugin)

    # ------------------------------------------------------------------ #
    # descriptor

    def _implemented_methods(self) -> List[str]:
        assert self._plugin is not None
        cls = type(self._plugin)
        methods: List[str] = []
        for method, hook in HOOK_METHODS.items():
            if method == "plugin.init":
                methods.append(method)  # init is always served (no-op by default)
            elif _overrides(cls, hook):
                methods.append(method)
        # Keep service discovery callable for every compatibility package. The
        # base hook returns ``None`` when a plugin does not register services,
        # which lets the daemon poll uniformly without treating that normal
        # case as a capability error.
        if "plugin.services" not in methods:
            methods.append("plugin.services")
        # Keep the callable bridge available even when a package only exposes
        # a service/route/command contribution.  It is an internal session
        # method and is not part of the legacy hook contribution flags.
        if any(name in methods for name in ("plugin.services", "plugin.routes", "plugin.commands")):
            methods.append(CALL_METHOD)
        if eventmanager.registered_event_types():
            methods.append(EVENT_METHOD)
        return methods

    def _build_descriptor(self) -> Dict[str, Any]:
        assert self._plugin is not None
        plugin = self._plugin
        methods = self._implemented_methods()
        declared = [
            {
                "method": m,
                "input": _INPUT_SCHEMA,
                "output": _OUTPUT_SCHEMAS.get(m, {"type": ["object", "null"]}),
            }
            for m in methods
        ]
        contributions = {
            "form": "plugin.form" in methods,
            "page": "plugin.page" in methods,
            "commands": "plugin.commands" in methods,
            "services": _overrides(type(plugin), "get_service"),
            "routes": "plugin.routes" in methods,
            "module": _overrides(type(plugin), "get_module"),
            "actions": _overrides(type(plugin), "get_actions"),
            "dashboard": _overrides(type(plugin), "get_dashboard"),
            "dashboard_meta": _overrides(type(plugin), "get_dashboard_meta"),
            "render_mode": _overrides(type(plugin), "get_render_mode"),
            "sidebar_nav": _overrides(type(plugin), "get_sidebar_nav"),
        }
        return {
            "session_protocol": SESSION_PROTOCOL,
            "plugin": {
                "id": self._context.plugin_id if self._context else "",
                "name": plugin.plugin_name or type(plugin).__name__,
                "version": str(plugin.plugin_version or ""),
            },
            "methods": declared,
            "events": _subscription_names(eventmanager.registered_event_types()),
            "contributions": contributions,
        }

    # ------------------------------------------------------------------ #
    # request dispatch

    def _safe_dispatch(self, request_id: Any, method: str, message: Dict[str, Any]) -> None:
        with self._inflight_lock:
            entry = self._inflight.setdefault(request_id, {"cancelled": False})
        if entry["cancelled"] and method != "$/shutdown":
            self._forget(request_id)
            self._transport.respond_error(
                request_id, _CODE_CANCELLED, "call cancelled by host ($/cancel) before it started"
            )
            return
        install_cancel_probe(lambda: bool(entry["cancelled"]))
        try:
            result = self._dispatch(method, message.get("params"))
        except PluginCancelledError:
            self._forget(request_id)
            self._transport.respond_error(
                request_id, _CODE_CANCELLED, "call cancelled by plugin ($/cancel)"
            )
            return
        except PluginUnsupportedSymbol as err:
            self._forget(request_id)
            self._transport.respond_error(
                request_id, _CODE_UNSUPPORTED, str(err), {"exception": type(err).__name__}
            )
            return
        except PluginError as err:
            self._forget(request_id)
            self._transport.respond_error(
                request_id, _CODE_INTERNAL, str(err), {"exception": type(err).__name__}
            )
            return
        except Exception as err:  # noqa: BLE001 - plugin bugs must not kill the session
            _logger.error("plugin method %s raised:\n%s", method, traceback.format_exc())
            self._forget(request_id)
            self._transport.respond_error(
                request_id, _CODE_INTERNAL, str(err), {"exception": type(err).__name__}
            )
            return
        cancelled = bool(entry.get("cancelled"))
        self._forget(request_id)
        if cancelled and method != "$/shutdown":
            self._transport.respond_error(
                request_id, _CODE_CANCELLED, "call cancelled by host ($/cancel)"
            )
            return
        try:
            self._transport.respond(request_id, result)
        except Exception as err:  # noqa: BLE001 - never strand the host without a response
            _logger.error("response serialization failed for %s: %s\n%s",
                          method, err, traceback.format_exc())
            self._transport.respond_error(
                request_id, _CODE_INTERNAL, f"serialization failed: {err}"
            )
        if method == "$/shutdown":
            # Responded; the host now expects the process to release and exit.
            self._transport.inbox.put({"__shutdown__": True})

    def _dispatch(self, method: str, params: Any) -> Any:
        assert self._plugin is not None
        if method == "$/describe":
            return self._full_descriptor()
        if method == "$/shutdown":
            self._shutting_down.set()
            try:
                self._plugin.stop_service()
            finally:
                try:
                    self._plugin.close()
                finally:
                    eventmanager.stop()
            return {}
        if method == CALL_METHOD:
            return self._call_handle(params)
        if method == EVENT_METHOD:
            if not isinstance(params, dict):
                raise PluginProtocolError("plugin.event requires event parameters")
            self._handle_event(params, strict=True)
            return None
        hook = HOOK_METHODS.get(method)
        if hook is None:
            raise PluginProtocolError(f"unknown method: {method}", code=_CODE_METHOD_NOT_FOUND)
        return self._run_hook(method, hook, params)

    def _call_handle(self, params: Any) -> Any:
        """Invoke one handle emitted by a legacy contribution hook.

        Handles are generated by :func:`_callable_handle` and therefore use
        ``PluginClass.method`` for bound methods.  Requiring the class name to
        match the live plugin prevents a caller from turning this into an
        import or arbitrary object traversal primitive.
        """
        assert self._plugin is not None
        if not isinstance(params, dict):
            raise PluginProtocolError("plugin.call params must be an object", code=_CODE_INVALID_REQUEST)
        handle = params.get("handle")
        if not isinstance(handle, str) or len(handle) > 256:
            raise PluginProtocolError("plugin.call requires a callable handle", code=_CODE_INVALID_REQUEST)
        owner, separator, name = handle.rpartition(".")
        if not separator or owner != type(self._plugin).__name__ or not name.isidentifier():
            raise PluginUnsupportedSymbol(f"plugin.call {handle}", "only handles returned by this plugin instance are callable")
        func = getattr(self._plugin, name, None)
        if not callable(func):
            raise PluginUnsupportedSymbol(f"plugin.call {handle}", "the contribution handle is no longer available")
        with self._handles_lock:
            if handle not in self._callable_handles:
                raise PluginUnsupportedSymbol(
                    f"plugin.call {handle}",
                    "only callable handles returned by a contribution hook are callable",
                )
        args = params.get("args", [])
        kwargs = params.get("kwargs", {})
        if not isinstance(args, list) or not isinstance(kwargs, dict):
            raise PluginProtocolError("plugin.call args must be an array and kwargs an object", code=_CODE_INVALID_REQUEST)
        result = func(*args, **kwargs)
        if inspect.iscoroutine(result):
            result = _run_coroutine_blocking(result)
        return result

    def _run_hook(self, method: str, hook: str, params: Any) -> Any:
        assert self._plugin is not None
        func: Callable[..., Any] = getattr(self._plugin, hook)
        if method == "plugin.init":
            config: Optional[Dict[str, Any]]
            if params is None:
                config = None
            elif isinstance(params, dict) and set(params.keys()) == {"config"}:
                config = params.get("config")
            elif isinstance(params, dict):
                config = params
            else:
                raise PluginProtocolError("plugin.init params must be an object",
                                          code=_CODE_INVALID_REQUEST)
            result = func(config)
        elif method == "plugin.dashboard":
            if params is None:
                params = {}
            if not isinstance(params, dict):
                raise PluginProtocolError("plugin.dashboard params must be an object",
                                          code=_CODE_INVALID_REQUEST)
            key = str(params.get("key") or "")
            kwargs = params.get("kwargs")
            if kwargs is None:
                kwargs = {name: value for name, value in params.items() if name != "key"}
            kwargs = kwargs or {}
            if not isinstance(kwargs, dict):
                raise PluginProtocolError("plugin.dashboard kwargs must be an object",
                                          code=_CODE_INVALID_REQUEST)
            result = func(key, **kwargs)
        else:
            result = func()
        if inspect.iscoroutine(result):
            result = _run_coroutine_blocking(result)
        if method in ("plugin.services", "plugin.routes", "plugin.commands"):
            handles: Set[str] = set()

            def collect(value: Any) -> None:
                if callable(value):
                    handles.add(_callable_handle(value))
                elif is_dataclass(value) and not isinstance(value, type):
                    for field in fields(value):
                        collect(getattr(value, field.name))
                elif isinstance(value, dict):
                    for item in value.values():
                        collect(item)
                elif isinstance(value, (list, tuple, set, frozenset)):
                    for item in value:
                        collect(item)

            collect(result)
            with self._handles_lock:
                self._callable_handles.update(handles)
        return result

    def _full_descriptor(self) -> Dict[str, Any]:
        descriptor = dict(self._descriptor or {})
        schemas = {
            entry["method"]: {"input": entry["input"], "output": entry["output"]}
            for entry in descriptor.get("methods", [])
        }
        schemas["$/describe"] = {"input": _INPUT_SCHEMA, "output": _OUTPUT_SCHEMAS["$/describe"]}
        schemas["$/shutdown"] = {"input": _INPUT_SCHEMA, "output": _OUTPUT_SCHEMAS["$/shutdown"]}
        schemas["$/cancel"] = {
            "input": {"type": "object", "properties": {"id": {}}},
            "output": {"type": "null"},
        }
        schemas["$/event"] = {
            "input": {
                "type": "object",
                "properties": {
                    "subscription": {"type": "string"},
                    "sequence": {"type": "integer"},
                    "event": {"type": ["object", "string"]},
                    "data": {"type": "object"},
                },
            },
            "output": {"type": "null"},
        }
        descriptor["schemas"] = schemas
        return descriptor

    # ------------------------------------------------------------------ #
    # events / cancellation

    def _handle_event(self, params: Dict[str, Any], *, strict: bool = False) -> None:
        subscription = params.get("subscription")
        event = params.get("event")
        kind: Optional[str] = None
        if isinstance(event, dict):
            raw = event.get("kind") or event.get("event_type") or event.get("type")
            kind = str(raw) if raw else None
        elif isinstance(event, str):
            kind = event
        kind = str(subscription or kind or "")
        if not kind:
            if strict:
                raise PluginProtocolError("plugin.event requires an event kind or subscription")
            _logger.error("$/event without a subscription/kind: %.120r", params)
            return
        upstream_value = EVENT_SUBSCRIPTION_ALIASES.get(kind, kind)
        event_type: Any = upstream_value
        try:
            event_type = EventType(upstream_value)
        except ValueError:
            pass
        data = params.get("data") or {}
        payload: Dict[str, Any] = dict(data) if isinstance(data, dict) else {"value": data}
        payload["__subscription__"] = str(subscription or kind)
        if params.get("sequence") is not None:
            payload["__sequence__"] = params["sequence"]
        if isinstance(event, dict):
            payload["__event__"] = event
        event_data = WebhookEventInfo.model_validate(payload) if upstream_value == "webhook.message" else payload
        dispatched = eventmanager.dispatch(
            Event(event_type=event_type, event_data=event_data, event_id=str(params.get("delivery_id") or "")),
            raise_errors=strict,
        )
        if dispatched == 0:
            if strict:
                raise PluginProtocolError(f"no handler for declared event {kind}")
            _logger.info("no handler for event %s in this session", kind)

    def _handle_cancel(self, params: Dict[str, Any]) -> None:
        target = params.get("id")
        with self._inflight_lock:
            entry = self._inflight.get(target)
            if entry is not None:
                entry["cancelled"] = True
            else:
                # Cancel arrived before dispatch started: pre-mark the request.
                self._inflight[target] = {"cancelled": True}

    def _forget(self, request_id: Any) -> None:
        with self._inflight_lock:
            self._inflight.pop(request_id, None)


# --------------------------------------------------------------------- #
# helpers


def _first_present(*values: Any) -> Any:
    for value in values:
        if value not in (None, ""):
            return value
    return None


def _overrides(cls: type, hook: str) -> bool:
    """True when the plugin class provides its own implementation."""
    from bridge.base import _PluginBase as _Base

    base_impl = getattr(_Base, hook, None)
    impl = getattr(cls, hook, None)
    if impl is None:
        return False
    for klass in cls.__mro__:
        if klass is _Base:
            return False
        if hook in klass.__dict__:
            return klass.__dict__[hook] is not base_impl
    return False


def _subscription_names(registered: Set[str]) -> List[str]:
    reverse = {value: key for key, value in EVENT_SUBSCRIPTION_ALIASES.items()}
    names: List[str] = []
    for value in sorted(registered):
        name = reverse.get(value, value)
        if name not in names:
            names.append(name)
    return names


def _instantiate(module: Any, class_name: Optional[str]) -> _PluginBase:
    """Construct the plugin class named by the manifest/session params."""
    candidate: Optional[Any] = None
    if class_name:
        candidate = getattr(module, str(class_name), None)
        if candidate is None:
            raise PluginProtocolError(f"class {class_name!r} not found in {module.__name__}")
    else:
        for value in vars(module).values():
            if isinstance(value, type) and issubclass(value, _PluginBase) and value is not _PluginBase:
                candidate = value
                break
    if not (isinstance(candidate, type) and issubclass(candidate, _PluginBase)):
        raise PluginProtocolError("no _PluginBase subclass found in the plugin entry")
    try:
        return candidate()
    except TypeError as err:
        raise PluginProtocolError(f"plugin constructor failed: {err}") from err


def _run_coroutine_blocking(coro: Any) -> Any:
    """Run an ``await``-returning hook on a private loop (one hook call)."""
    import asyncio

    loop = asyncio.new_event_loop()
    try:
        return loop.run_until_complete(coro)
    finally:
        loop.close()


def _build_context(params: Dict[str, Any]) -> SessionContext:
    return SessionContext(
        plugin_id=str(params.get("plugin_id") or os.environ.get("MOVIEPILOT_PLUGIN_ID") or ""),
        instance_id=str(
            params.get("instance_id") or os.environ.get("MOVIEPILOT_PLUGIN_INSTANCE") or ""
        ),
        language=str(params.get("language") or "en"),
        configuration=dict(params.get("configuration") or {}),
        engine=dict(params.get("engine") or {}),
        limits=dict(params.get("limits") or {}),
        capabilities=dict(params.get("capabilities") or {}),
        raw_params=dict(params),
    )


def main() -> int:
    """Entry point: run one session process; exit code 0 on clean shutdown."""
    # The transport owns the real stdout; plugin code that prints goes to
    # stderr (the host's bounded per-plugin log) instead of corrupting frames.
    transport = Transport(stdin=sys.stdin, stdout=sys.stdout)
    sys.stdout = sys.stderr
    session = PluginSession(transport)
    try:
        return session.serve_forever()
    except PluginProtocolError as err:
        _logger.error("protocol error: %s", err)
        return 2
    except KeyboardInterrupt:
        return 130


if __name__ == "__main__":
    sys.exit(main())
