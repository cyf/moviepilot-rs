"""
Shared exception types for the compat compatibility shim.

Every failure the shim produces is an :class:`PluginError` subclass so host
code can distinguish shim faults from arbitrary plugin bugs.
"""

from __future__ import annotations

from typing import Any, Optional

__all__ = [
    "PluginError",
    "PluginUnsupportedSymbol",
    "PluginHostError",
    "PluginCancelledError",
    "PluginProtocolError",
]


class PluginError(Exception):
    """Base error raised by the compatibility shim."""


class PluginUnsupportedSymbol(PluginError):
    """
    Raised when a legacy symbol or engine operation has no shim backing.

    The shim never answers with a silent stub: unknown attributes,
    helpers and engine operations fail loudly with this type (the protocol
    document requires exactly this behaviour).
    """

    def __init__(self, symbol: str, detail: Optional[str] = None) -> None:
        self.symbol = symbol
        message = f"PluginUnsupportedSymbol: {symbol} is not supported by the MoviePilot compat shim"
        if detail:
            message = f"{message} ({detail})"
        super().__init__(message)


class PluginHostError(PluginError):
    """
    Raised when a reverse call (``$/call``/``$/notify``/``$/publish``) fails.

    :param operation: engine operation or notification that failed
    :param code: JSON-RPC error code returned by the host, when any
    :param message: host-provided error message
    """

    def __init__(self, operation: str, code: Optional[int], message: str) -> None:
        self.operation = operation
        self.code = code
        super().__init__(f"engine call {operation!r} failed: host error {code}: {message}")


class PluginCancelledError(PluginError):
    """Raised (or observed) when the host cancelled an in-flight call."""

    def __init__(self, request_id: Any) -> None:
        self.request_id = request_id
        super().__init__(f"request {request_id!r} was cancelled by the host ($/cancel)")


class PluginProtocolError(PluginError):
    """Raised on newline-delimited JSON-RPC framing or handshake violations."""

    def __init__(self, message: str, code: int = -32600) -> None:
        self.code = code
        super().__init__(message)
