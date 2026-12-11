"""
``PluginChain`` facade over reverse calls.

Upstream plugins reach application services through ``self.chain.<method>``
(``app.chain.base.ChainBase``). The shim maps the commonly-used subset to
engine operations from ``packages/core/src/operations/catalog.json`` via
``$/call``, and message posting to ``$/notify``. Any other attribute access
raises :class:`bridge.errors.PluginUnsupportedSymbol` with the
supported list, so nothing is silently stubbed.
"""

from __future__ import annotations

from typing import Any, Dict, List, Optional

from .context import require_bridge
from .errors import PluginUnsupportedSymbol
from .schemas import Message, to_json

__all__ = ["ChainBase", "PluginChain", "SUPPORTED_CHAIN_OPERATIONS"]

#: Upstream chain method -> engine operation. ``None`` means "$/notify".
SUPPORTED_CHAIN_OPERATIONS: Dict[str, Optional[str]] = {
    "recognize": "recognize",
    "search_medias": "search",
    "search_torrents": "search_resources",
    "search_people": "search_people",
    "search_collections": "search_collections",
    "download": "submit",
    "submit": "submit",
    "submit_on": "submit_on",
    "list_torrents": "downloads",
    "downloads": "downloads",
    "download_history": "download_history",
    "control_download": "control_download",
    "subscriptions": "subscriptions",
    "add_subscribe": "save_subscription",
    "update_subscribe": "save_subscription",
    "delete_subscribe": "delete_subscription",
    "subscription_history": "subscription_history",
    "library": "library",
    "library_inventory": "library_inventory",
    "refresh_library": "refresh_library",
    "media_server_libraries": "media_server_libraries",
    "sync_server_library": "sync_server_library",
    "preview_organization": "preview_organization",
    "execute_organization": "execute_organization",
    "run_subscriptions": "run_subscriptions",
    "run_rss": "run_rss",
    "post_message": None,  # $/notify
}


class PluginChain:
    """Service facade handed to plugins as ``self.chain``."""

    # ------------------------------------------------------------------ #
    # notifications
    # ------------------------------------------------------------------ #

    def post_message(self, message: Message, **legacy: Any) -> Any:
        """Send a user notification through ``$/notify``."""
        payload = message.to_payload() if isinstance(message, Message) else to_json(message)
        if legacy:
            payload.update(to_json(dict(legacy)))
        return require_bridge().notify(
            title=str(payload.get("title") or ""),
            text=str(payload.get("text") or ""),
            channel=payload.get("channel"),
            extra=payload,
        )

    # ------------------------------------------------------------------ #
    # discovery / metadata
    # ------------------------------------------------------------------ #

    def recognize(self, name: str) -> Any:
        return require_bridge().call("recognize", {"name": name})

    def search_medias(self, query: str, **_: Any) -> Any:
        return require_bridge().call("search", {"query": query})

    def search_torrents(self, query: str, **_: Any) -> Any:
        return require_bridge().call("search_resources", {"query": query})

    def search_people(self, query: str, page: int = 1) -> Any:
        return require_bridge().call("search_people", {"query": query, "page": page})

    def search_collections(self, query: str, page: int = 1) -> Any:
        return require_bridge().call("search_collections", {"query": query, "page": page})

    # ------------------------------------------------------------------ #
    # downloads
    # ------------------------------------------------------------------ #

    def download(self, *args: Any, **kwargs: Any) -> Any:
        """
        Submit a download. Legacy positional calls (title/image/mtype/year/…)
        are passed through as arguments; engine callers should use
        ``release_id``.
        """
        arguments: Dict[str, Any] = dict(kwargs)
        if args and "query" not in arguments:
            arguments["query"] = str(args[0])
        return require_bridge().call("submit", arguments)

    def submit(self, release_id: str, **kwargs: Any) -> Any:
        return require_bridge().call("submit", {"release_id": release_id, **to_json(kwargs)})

    def submit_on(self, release_id: str, **kwargs: Any) -> Any:
        return require_bridge().call("submit_on", {"release_id": release_id, **to_json(kwargs)})

    def list_torrents(self, hashs: Optional[List[str]] = None, **kwargs: Any) -> Any:
        arguments: Dict[str, Any] = dict(to_json(kwargs))
        if hashs is not None:
            arguments["hashs"] = hashs
        return require_bridge().call("downloads", arguments)

    def downloads(self, **kwargs: Any) -> Any:
        return require_bridge().call("downloads", to_json(kwargs))

    def download_history(self) -> Any:
        return require_bridge().call("download_history", {})

    def control_download(self, hash: str, action: str) -> Any:  # noqa: A002 - legacy name
        return require_bridge().call("control_download", {"hash": hash, "action": action})

    # ------------------------------------------------------------------ #
    # subscriptions
    # ------------------------------------------------------------------ #

    def subscriptions(self) -> Any:
        return require_bridge().call("subscriptions", {})

    def add_subscribe(self, *args: Any, **kwargs: Any) -> Any:
        return require_bridge().call("save_subscription", self._subscribe_arguments(args, kwargs))

    def update_subscribe(self, *args: Any, **kwargs: Any) -> Any:
        return require_bridge().call("save_subscription", self._subscribe_arguments(args, kwargs))

    def delete_subscribe(self, subscribe_id: Any) -> Any:
        return require_bridge().call("delete_subscription", {"id": str(subscribe_id)})

    def subscription_history(self, **kwargs: Any) -> Any:
        arguments = to_json(kwargs) or {}
        if "request" not in arguments:
            arguments = {"request": arguments}
        return require_bridge().call("subscription_history", arguments)

    def run_subscriptions(self) -> Any:
        return require_bridge().call("run_subscriptions", {})

    def run_rss(self) -> Any:
        return require_bridge().call("run_rss", {})

    @staticmethod
    def _subscribe_arguments(args: tuple, kwargs: dict) -> Dict[str, Any]:
        arguments = dict(to_json(kwargs))
        if args:
            first = to_json(args[0])
            if "subscription" not in arguments:
                arguments["subscription"] = first
        return arguments

    # ------------------------------------------------------------------ #
    # library / media server
    # ------------------------------------------------------------------ #

    def library(self) -> Any:
        return require_bridge().call("library", {})

    def library_inventory(self) -> Any:
        return require_bridge().call("library_inventory", {})

    def refresh_library(self) -> Any:
        return require_bridge().call("refresh_library", {})

    def media_server_libraries(self, server_id: Optional[str] = None) -> Any:
        arguments: Dict[str, Any] = {}
        if server_id:
            arguments["id"] = server_id
        return require_bridge().call("media_server_libraries", arguments)

    def sync_server_library(self) -> Any:
        return require_bridge().call("sync_server_library", {})

    def preview_organization(self, **kwargs: Any) -> Any:
        return require_bridge().call("preview_organization", to_json(kwargs))

    def execute_organization(self, **kwargs: Any) -> Any:
        return require_bridge().call("execute_organization", to_json(kwargs))

    # ------------------------------------------------------------------ #
    # anything else is explicitly unsupported
    # ------------------------------------------------------------------ #

    def __getattr__(self, name: str) -> Any:
        if name.startswith("__") and name.endswith("__"):
            raise AttributeError(name)
        raise PluginUnsupportedSymbol(
            f"chain.{name}",
            "supported chain operations: " + ", ".join(sorted(SUPPORTED_CHAIN_OPERATIONS)),
        )


#: Upstream plugins occasionally type-annotate against ``ChainBase``.
ChainBase = PluginChain
