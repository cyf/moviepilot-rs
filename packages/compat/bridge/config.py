"""
``app.core.config.settings`` replacement backed by the session context.

The shim exposes the small subset of settings that a plugin session can
answer for; every other attribute raises
:class:`bridge.errors.PluginUnsupportedSymbol` on access rather
than silently returning ``None``.
"""

from __future__ import annotations

from pathlib import Path
from typing import Any, Optional

from .context import get_context, session_dir
from .errors import PluginUnsupportedSymbol

__all__ = ["Settings", "settings"]


class Settings:
    """
    Session-scoped settings facade.

    Known attributes resolve from the ``$/initialize`` context and the
    protocol environment; unknown attributes raise
    :class:`PluginUnsupportedSymbol` naming the attribute. ``MP_DOMAIN`` is
    provided as a callable because ``post_message`` links call it.
    """

    def MP_DOMAIN(self, path: str = "") -> str:  # noqa: N802 - legacy spelling
        """Build a web UI deep link from the session's ``webui_base`` if set."""
        ctx = get_context()
        base = ""
        if ctx is not None:
            base = str(ctx.raw_params.get("webui_base") or ctx.engine.get("webui_base") or "")
        if not base:
            base = "http://127.0.0.1:5173/"
        return f"{base.rstrip('/')}/{str(path).lstrip('/')}"

    def __getattr__(self, name: str) -> Any:
        if name.startswith("_"):
            raise AttributeError(name)
        # Explicitly-known, context-independent attributes.
        if name == "PLUGIN_DATA_PATH":
            return session_dir()
        ctx = get_context()
        if ctx is None:
            raise PluginUnsupportedSymbol(
                f"settings.{name}",
                "no $/initialize handshake is bound yet; settings values exist only inside a session",
            )
        if name == "PLUGINS_PATH":
            return Path(str(ctx.raw_params.get("plugins_path") or session_dir()))
        if name == "MOVIEPILOT_VERSION":
            return ctx.engine_version
        if name == "DEFAULT_LANGUAGE":
            return ctx.language
        # Uppercase keys mirrored from the per-plugin configuration block.
        for key in (name, name.lower()):
            if key in ctx.configuration:
                return ctx.configuration[key]
        if name in ctx.engine:
            return ctx.engine[name]
        raise PluginUnsupportedSymbol(
            f"settings.{name}",
            "the session context does not carry this setting; see packages/compat/README.md for the covered surface",
        )


#: Singleton bound at import time for ``from app.core.config import settings``.
settings: Settings = Settings()
