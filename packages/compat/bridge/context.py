"""
Session context and the host bridge interface.

The session process binds exactly one :class:`SessionContext` and one
:class:`HostBridge` implementation (``bridge.host`` provides it)
before any plugin code is imported. Plugin-facing modules (settings, chain,
data oper, base class) reach the host exclusively through
:func:`get_bridge` / :func:`require_bridge`, so they never touch stdio
directly and stay importable from tests.
"""

from __future__ import annotations

import os
import threading
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Dict, Optional, Protocol

from .errors import PluginError

__all__ = [
    "SessionContext",
    "HostBridge",
    "NullBridge",
    "bind_context",
    "get_context",
    "bind_host_bridge",
    "get_bridge",
    "require_bridge",
    "session_dir",
]


@dataclass
class SessionContext:
    """
    Immutable data delivered by the host in the ``$/initialize`` handshake
    plus the protocol environment variables.
    """

    plugin_id: str
    instance_id: str
    language: str = "en"
    configuration: Dict[str, Any] = field(default_factory=dict)
    engine: Dict[str, Any] = field(default_factory=dict)
    limits: Dict[str, Any] = field(default_factory=dict)
    capabilities: Dict[str, Any] = field(default_factory=dict)
    raw_params: Dict[str, Any] = field(default_factory=dict)

    @property
    def data_dir(self) -> Path:
        """Private data directory (``MOVIEPILOT_PLUGIN_DATA_DIR``)."""
        return session_dir()

    @property
    def engine_version(self) -> str:
        value = self.engine.get("version")
        return str(value) if value is not None else "unknown"

    @property
    def call_seconds(self) -> float:
        try:
            return float(self.limits.get("call_seconds", 30))
        except (TypeError, ValueError):
            return 30.0


@dataclass
class CallResult:
    """Placeholder type marker; reverse calls return decoded JSON values."""


class HostBridge(Protocol):
    """The reverse-call surface the host implementation must provide."""

    def call(self, operation: str, arguments: Optional[Dict[str, Any]] = None) -> Any:
        """Send ``$/call`` and return the host result payload."""
        ...

    def notify(
        self,
        title: str,
        text: str,
        channel: Optional[str] = None,
        extra: Optional[Dict[str, Any]] = None,
    ) -> Any:
        """Send ``$/notify`` for a user notification."""
        ...

    def publish(self, event: str, data: Optional[Dict[str, Any]] = None) -> Any:
        """Send ``$/publish`` for a plugin-defined event."""
        ...


class NullBridge:
    """
    Default bridge used before the handshake completes.

    Every operation raises a clear :class:`PluginError` instead of returning
    a silent stub, so plugin code that runs outside a session fails loudly.
    """

    def call(self, operation: str, arguments: Optional[Dict[str, Any]] = None) -> Any:
        raise PluginError(
            f"engine call {operation!r} requested before the $/initialize handshake bound a host bridge"
        )

    def notify(self, title: str, text: str, channel: Optional[str] = None,
               extra: Optional[Dict[str, Any]] = None) -> Any:
        raise PluginError("$/notify requested before the $/initialize handshake bound a host bridge")

    def publish(self, event: str, data: Optional[Dict[str, Any]] = None) -> Any:
        raise PluginError("$/publish requested before the $/initialize handshake bound a host bridge")


_lock = threading.RLock()
_context: Optional[SessionContext] = None
_bridge: Any = NullBridge()


def bind_context(context: SessionContext) -> None:
    """Install the session context (called once by the host after handshake)."""
    global _context
    with _lock:
        _context = context


def get_context() -> Optional[SessionContext]:
    """Return the bound session context, or ``None`` before handshake."""
    with _lock:
        return _context


def bind_host_bridge(bridge: Any) -> None:
    """Install the live host bridge implementation."""
    global _bridge
    with _lock:
        _bridge = bridge


def get_bridge() -> Any:
    """Return the current bridge (a :class:`NullBridge` before handshake)."""
    with _lock:
        return _bridge


def require_bridge() -> Any:
    """
    Return the live bridge or raise when no session is bound yet.

    :raises PluginError: the handshake has not installed a real bridge
    """
    with _lock:
        bridge = _bridge
    if isinstance(bridge, NullBridge):
        raise PluginError(
            "no active host session: the plugin can only call engine operations inside a running $/initialize handshake"
        )
    return bridge


_cancel_local = threading.local()


def install_cancel_probe(probe: Any) -> None:
    """
    Bind a cancellation probe to the current worker thread.

    The session host calls this before running a ``plugin.*`` hook so
    long-running plugin work can cooperatively honour ``$/cancel``.
    """
    _cancel_local.probe = probe


def current_call_cancelled() -> bool:
    """True when the host cancelled the call running on this thread."""
    probe = getattr(_cancel_local, "probe", None)
    if probe is None:
        return False
    try:
        return bool(probe())
    except Exception:  # noqa: BLE001 - a broken probe must not break plugins
        return False


def session_dir() -> Path:
    """
    Resolve the private data directory for this session.

    Prefers ``MOVIEPILOT_PLUGIN_DATA_DIR`` from the protocol environment and
    falls back to a per-instance directory under the platform temp area so
    local tooling never writes into the source tree.
    """
    env = os.environ.get("MOVIEPILOT_PLUGIN_DATA_DIR")
    if env:
        path = Path(env)
    else:
        import tempfile

        instance = os.environ.get("MOVIEPILOT_PLUGIN_INSTANCE", "default")
        path = Path(tempfile.gettempdir()) / "moviepilot-compat" / instance
    path.mkdir(parents=True, exist_ok=True)
    return path


def instance_id() -> str:
    """Return ``MOVIEPILOT_PLUGIN_INSTANCE`` or the context plugin id."""
    env = os.environ.get("MOVIEPILOT_PLUGIN_INSTANCE")
    if env:
        return env
    ctx = get_context()
    return ctx.instance_id if ctx else "default"


def plugin_id() -> str:
    """Return ``MOVIEPILOT_PLUGIN_ID`` or the context plugin id."""
    env = os.environ.get("MOVIEPILOT_PLUGIN_ID")
    if env:
        return env
    ctx = get_context()
    return ctx.plugin_id if ctx else "default"
