"""
In-process event registry.

Plugins decorate handlers with ``@eventmanager.register(EventType.X)``.
The shim records those registrations (so the session
descriptor can advertise subscriptions) and dispatches host-pushed
``$/event`` notifications to them. Both synchronous and ``async def``
handlers are supported; coroutines run on a dedicated private event loop.

Because registration happens at import time on *unbound* methods, the host
binds the constructed plugin instance with :meth:`EventManager.bind_instance`
so instance-method handlers receive ``self``.
"""

from __future__ import annotations

import asyncio
import inspect
import threading
import traceback
from dataclasses import dataclass, field
from enum import Enum
from typing import Any, Callable, Dict, Iterable, List, Optional, Set, Union

from .log import get_logger

__all__ = ["Event", "EventManager", "eventmanager"]

_EventHandler = Callable[..., Any]
_logger = get_logger("events")


def _etype_value(etype: Union[Enum, str]) -> str:
    """Normalize an EventType/ChainEventType member or raw string to its value."""
    return str(etype.value) if isinstance(etype, Enum) else str(etype)


@dataclass
class Event:
    """Legacy ``app.core.event.Event`` shape."""

    event_type: Union[Enum, str]
    event_data: Any = field(default_factory=dict)
    priority: int = 0
    event_id: str = ""

    def __post_init__(self) -> None:
        if self.event_data is None:
            self.event_data = {}

    @property
    def type_value(self) -> str:
        return _etype_value(self.event_type)

    def __repr__(self) -> str:  # pragma: no cover - diagnostics only
        return f"<Event {self.type_value} id={self.event_id!r}>"


@dataclass
class _Registration:
    etypes: Set[str]
    handler: _EventHandler
    name: str


class EventManager:
    """Records ``@register`` handlers and dispatches events to them."""

    def __init__(self) -> None:
        self._lock = threading.RLock()
        self._registrations: List[_Registration] = []
        self._instance: Optional[object] = None
        self._loop: Optional[asyncio.AbstractEventLoop] = None
        self._loop_thread: Optional[threading.Thread] = None

    # ------------------------------------------------------------------ #
    # registration
    # ------------------------------------------------------------------ #

    def register(
        self, etype: Union[Enum, str, Iterable[Union[Enum, str]]]
    ) -> Callable[[_EventHandler], _EventHandler]:
        """
        Decorator: ``@eventmanager.register(EventType.X)``.

        Accepts a single event type or an iterable of them and returns the
        function unchanged so normal attribute access keeps working.
        """
        if isinstance(etype, (Enum, str)):
            values = {_etype_value(etype)}
        else:
            values = {_etype_value(item) for item in etype}

        def decorator(func: _EventHandler) -> _EventHandler:
            with self._lock:
                self._registrations.append(
                    _Registration(etypes=values, handler=func, name=getattr(func, "__qualname__", repr(func)))
                )
            return func

        return decorator

    def bind_instance(self, instance: object) -> None:
        """Bind the constructed plugin object for unbound method handlers."""
        with self._lock:
            self._instance = instance

    def registered_event_types(self) -> Set[str]:
        """Event type values recorded by ``register`` (for the descriptor)."""
        with self._lock:
            values: Set[str] = set()
            for reg in self._registrations:
                values |= reg.etypes
            return values

    def handlers_for(self, type_value: str) -> List[_Registration]:
        with self._lock:
            return [reg for reg in self._registrations if type_value in reg.etypes]

    # ------------------------------------------------------------------ #
    # dispatch
    # ------------------------------------------------------------------ #

    def dispatch(self, event: Union[Event, str], data: Optional[Dict[str, Any]] = None, *, raise_errors: bool = False) -> int:
        """
        Deliver an event to every registered handler.

        Handler exceptions are logged while remaining handlers still run.
        With ``raise_errors=True``, the first exception is raised after
        dispatch so acknowledged calls report failure. Notification delivery
        leaves exceptions isolated from the protocol reader.

        :return: number of handlers invoked
        """
        if isinstance(event, Event):
            resolved: Event = event
        else:
            resolved = Event(event_type=event, event_data=data or {})
        regs = self.handlers_for(resolved.type_value)
        invoked = 0
        first_error = None
        for reg in regs:
            invoked += 1
            try:
                self._invoke(reg.handler, resolved)
            except Exception as error:  # noqa: BLE001 - handlers must not kill the session
                first_error = first_error or error
                _logger.error(
                    "event handler %s failed for %s:\n%s",
                    reg.name,
                    resolved.type_value,
                    traceback.format_exc(),
                )
        if raise_errors and first_error is not None:
            raise first_error
        return invoked

    # Compatibility alias used by plugins that fire events themselves.
    def send_event(self, etype: Union[Enum, str], data: Optional[Dict[str, Any]] = None) -> None:
        """Dispatch locally; cross-plugin delivery is host-controlled."""
        self.dispatch(Event(event_type=etype, event_data=data or {}))

    def _invoke(self, handler: _EventHandler, event: Event) -> None:
        args: tuple = (event,)
        target = handler
        if not inspect.ismethod(handler) and self._looks_unbound_method(handler) and self._instance is not None:
            args = (self._instance, event)
        if inspect.iscoroutinefunction(target):
            # The coroutine object itself must be handed to the loop; calling
            # the function here would run it on the dispatch thread instead.
            future = asyncio.run_coroutine_threadsafe(
                target(*args), self._ensure_loop()
            )
            future.result(timeout=60)
        else:
            self._call(target, args)

    @staticmethod
    def _call(func: _EventHandler, args: tuple) -> Any:
        result = func(*args)
        if inspect.iscoroutine(result):
            loop = asyncio.get_event_loop_policy().new_event_loop()
            try:
                return loop.run_until_complete(result)
            finally:
                loop.close()
        return result

    @staticmethod
    def _looks_unbound_method(func: _EventHandler) -> bool:
        """True for plain functions declared in a class body (``Cls.method``)."""
        qualname = getattr(func, "__qualname__", "")
        params = list(inspect.signature(func).parameters)
        return "." in qualname and bool(params) and params[0] in ("self", "cls")

    def _ensure_loop(self) -> asyncio.AbstractEventLoop:
        """Start (once) a private loop thread for async handlers."""
        with self._lock:
            if self._loop is not None and self._loop.is_running():
                return self._loop
            loop = asyncio.new_event_loop()
            ready = threading.Event()

            def runner() -> None:
                asyncio.set_event_loop(loop)
                ready.set()
                loop.run_forever()

            thread = threading.Thread(target=runner, name="plugin-events-loop", daemon=True)
            thread.start()
            ready.wait(5)
            self._loop = loop
            self._loop_thread = thread
            return loop

    def stop(self) -> None:
        """Stop the async loop (called on ``$/shutdown``)."""
        with self._lock:
            loop, thread = self._loop, self._loop_thread
            self._loop = self._loop_thread = None
        if loop is not None and thread is not None:
            loop.call_soon_threadsafe(loop.stop)
            thread.join(timeout=3)


#: Module-level ``eventmanager`` singleton.
eventmanager = EventManager()
