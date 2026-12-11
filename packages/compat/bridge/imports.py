"""
Meta-path finder resolving legacy ``app.*`` imports to shim modules.

Module and symbol aliases that plugins import, restricted to what this
shim can back:

* fully backed           -> alias to a ``bridge`` module
* backed with caveats    -> aliased module that raises at attribute use
* no engine equivalent   -> :class:`_UnsupportedLoader` which raises
  :class:`bridge.errors.PluginUnsupportedSymbol` at import time

Virtual parent packages (``app``, ``app.core``, ...) synthesize on demand so
``import app.anything`` never falls through to an accidental filesystem
``app`` package. Unknown ``app.*`` children are blocked with the same clear
error. Unknown imports are never fuzzy-forwarded.
"""

from __future__ import annotations

import importlib
import importlib.abc
import importlib.machinery
import importlib.util
import sys
import types as _t
from dataclasses import dataclass
from typing import Dict, Optional, Sequence, Set

from .errors import PluginUnsupportedSymbol

__all__ = [
    "LegacyImportFinder",
    "install_legacy_import_hook",
    "uninstall_legacy_import_hook",
    "MODULE_ALIASES",
    "SYMBOL_ALIASES",
    "UNSUPPORTED_MODULES",
    "VIRTUAL_ROOTS",
]

_SHIM = "bridge"

# --------------------------------------------------------------------- #
# fully-backed legacy module -> shim module
# --------------------------------------------------------------------- #
MODULE_ALIASES: Dict[str, str] = {
    # plugin contract
    "app.plugins": f"{_SHIM}.base",
    "app.plugins._PluginBase": f"{_SHIM}.base",
    "app.sdk.plugin": f"{_SHIM}.base",
    "app.sdk.plugin.base": f"{_SHIM}.base",
    "app.chain": f"{_SHIM}.chain",
    "app.chain.base": f"{_SHIM}.chain",
    # events
    "app.core.event": f"{_SHIM}.events",
    "app.runtime.events": f"{_SHIM}.events",
    "app.sdk.events": f"{_SHIM}.events",
    # configuration
    "app.core.config": f"{_SHIM}.config",
    "app.core.config.settings": f"{_SHIM}.config",
    "app.runtime.config": f"{_SHIM}.config",
    "app.sdk.config": f"{_SHIM}.config",
    # logging
    "app.log": f"{_SHIM}.log",
    "app.sdk.logging": f"{_SHIM}.log",
    "app.runtime.log": f"{_SHIM}.log",
    # schemas (stdlib enums and light models)
    "app.schemas.types": f"{_SHIM}.schemas",
    "app.schemas.message": f"{_SHIM}.schemas",
    "app.schemas.mediaserver": f"{_SHIM}.mediaserver",
    "app.schemas": f"{_SHIM}.schemas",
    # plugin data / system config operators (reverse-call backed)
    "app.db.oper.plugindata": f"{_SHIM}.data",
    "app.db.plugindata_oper": f"{_SHIM}.data",
    "app.db.oper.systemconfig": f"{_SHIM}.data",
    "app.db.systemconfig_oper": f"{_SHIM}.data",
    "app.db.oper.plugininstance": f"{_SHIM}.data",
}

#: ``from <module> import <Symbol>`` roots that need per-symbol redirection
#: onto the same shim modules.
SYMBOL_ALIASES: Dict[str, Dict[str, tuple]] = {
    "app.plugins": {
        "_PluginBase": (f"{_SHIM}.base", "_PluginBase"),
        "PluginChain": (f"{_SHIM}.chain", "PluginChain"),
        "PluginChian": (f"{_SHIM}.chain", "PluginChain"),  # legacy typo
    },
    "app.plugins._PluginBase": {
        "_PluginBase": (f"{_SHIM}.base", "_PluginBase"),
    },
    "app.sdk.plugin": {
        "_PluginBase": (f"{_SHIM}.base", "_PluginBase"),
        "PluginChain": (f"{_SHIM}.chain", "PluginChain"),
    },
    "app.schemas": {
        "WebhookEventInfo": (f"{_SHIM}.mediaserver", "WebhookEventInfo"),
        # Both spellings resolve.
        "MessageChannel": (f"{_SHIM}.schemas", "NotificationChannel"),
        "NotificationType": (f"{_SHIM}.schemas", "MessageType"),
    },
    "app.schemas.types": {
        "MessageChannel": (f"{_SHIM}.schemas", "NotificationChannel"),
        "NotificationType": (f"{_SHIM}.schemas", "MessageType"),
    },
}

# --------------------------------------------------------------------- #
# legacy modules with no honest engine backing -> raise at import
# --------------------------------------------------------------------- #
_UNSUPPORTED_REASON = "no engine operation backs this helper yet"
UNSUPPORTED_MODULES: Dict[str, str] = {
    # helpers
    "app.helper.agent": _UNSUPPORTED_REASON,
    "app.helper.audio": _UNSUPPORTED_REASON,
    "app.helper.browser": _UNSUPPORTED_REASON,
    "app.helper.cloudflare": _UNSUPPORTED_REASON,
    "app.helper.cookie": _UNSUPPORTED_REASON,
    "app.helper.cookiecloud": _UNSUPPORTED_REASON,
    "app.helper.directory": _UNSUPPORTED_REASON,
    "app.helper.display": _UNSUPPORTED_REASON,
    "app.helper.doh": _UNSUPPORTED_REASON,
    "app.helper.downloader": _UNSUPPORTED_REASON,
    "app.helper.format": _UNSUPPORTED_REASON,
    "app.helper.image": _UNSUPPORTED_REASON,
    "app.helper.interaction": _UNSUPPORTED_REASON,
    "app.helper.locale": _UNSUPPORTED_REASON,
    "app.helper.market": _UNSUPPORTED_REASON,
    "app.helper.mediaserver": _UNSUPPORTED_REASON,
    "app.helper.message": _UNSUPPORTED_REASON,
    "app.helper.module": _UNSUPPORTED_REASON,
    "app.helper.nfo": _UNSUPPORTED_REASON,
    "app.helper.notification": _UNSUPPORTED_REASON,
    "app.helper.ocr": _UNSUPPORTED_REASON,
    "app.helper.package": _UNSUPPORTED_REASON,
    "app.helper.passkey": _UNSUPPORTED_REASON,
    "app.helper.plugin": _UNSUPPORTED_REASON,
    "app.helper.progress": _UNSUPPORTED_REASON,
    "app.helper.redis": _UNSUPPORTED_REASON,
    "app.helper.resource": _UNSUPPORTED_REASON,
    "app.helper.rss": _UNSUPPORTED_REASON,
    "app.helper.rule": _UNSUPPORTED_REASON,
    "app.helper.scraper": _UNSUPPORTED_REASON,
    "app.helper.server": _UNSUPPORTED_REASON,
    "app.helper.service": _UNSUPPORTED_REASON,
    "app.helper.sites": _UNSUPPORTED_REASON,
    "app.helper.skill": _UNSUPPORTED_REASON,
    "app.helper.storage": _UNSUPPORTED_REASON,
    "app.helper.system": _UNSUPPORTED_REASON,
    "app.helper.thread": _UNSUPPORTED_REASON,
    "app.helper.torrent": _UNSUPPORTED_REASON,
    "app.helper.transferhistory": _UNSUPPORTED_REASON,
    "app.helper.twofa": _UNSUPPORTED_REASON,
    "app.helper.webpush": _UNSUPPORTED_REASON,
    "app.helper.wallpaper": _UNSUPPORTED_REASON,
    "app.helper.llm": _UNSUPPORTED_REASON,
    # utils
    "app.utils.common": _UNSUPPORTED_REASON,
    "app.utils.crypto": _UNSUPPORTED_REASON,
    "app.utils.debounce": _UNSUPPORTED_REASON,
    "app.utils.dom": _UNSUPPORTED_REASON,
    "app.utils.gc": _UNSUPPORTED_REASON,
    "app.utils.http": _UNSUPPORTED_REASON,
    "app.utils.identity": _UNSUPPORTED_REASON,
    "app.utils.ip": _UNSUPPORTED_REASON,
    "app.utils.jieba": _UNSUPPORTED_REASON,
    "app.utils.limit": _UNSUPPORTED_REASON,
    "app.utils.media": _UNSUPPORTED_REASON,
    "app.utils.mixins": _UNSUPPORTED_REASON,
    "app.utils.object": _UNSUPPORTED_REASON,
    "app.utils.otp": _UNSUPPORTED_REASON,
    "app.utils.security": _UNSUPPORTED_REASON,
    "app.utils.singleton": _UNSUPPORTED_REASON,
    "app.utils.site": _UNSUPPORTED_REASON,
    "app.utils.stdio": _UNSUPPORTED_REASON,
    "app.utils.structures": _UNSUPPORTED_REASON,
    "app.utils.string": _UNSUPPORTED_REASON,
    "app.utils.system": _UNSUPPORTED_REASON,
    "app.utils.timer": _UNSUPPORTED_REASON,
    "app.utils.tokens": _UNSUPPORTED_REASON,
    "app.utils.url": _UNSUPPORTED_REASON,
    "app.utils.web": _UNSUPPORTED_REASON,
    "app.utils.zhconv": _UNSUPPORTED_REASON,
    "app.utils.rust_accel": _UNSUPPORTED_REASON,
    "app.utils.coalesce": _UNSUPPORTED_REASON,
    # core / db / meta that need real engine services
    "app.core.auth": _UNSUPPORTED_REASON,
    "app.core.cache": _UNSUPPORTED_REASON,
    "app.core.context": _UNSUPPORTED_REASON,
    "app.core.metainfo": _UNSUPPORTED_REASON,
    "app.core.module": _UNSUPPORTED_REASON,
    "app.core.plugin": _UNSUPPORTED_REASON,
    "app.core.security": _UNSUPPORTED_REASON,
    "app.db": _UNSUPPORTED_REASON,
    "app.db.main": _UNSUPPORTED_REASON,
    "app.db.site_oper": _UNSUPPORTED_REASON,
    "app.db.subscribe_oper": _UNSUPPORTED_REASON,
    "app.db.user_oper": _UNSUPPORTED_REASON,
    "app.db.workflow_oper": _UNSUPPORTED_REASON,
    "app.domain": _UNSUPPORTED_REASON,
    "app.modules": _UNSUPPORTED_REASON,
    "app.agent": _UNSUPPORTED_REASON,
}

#: Roots synthesized as namespace-ish parent packages so ``app.<anything>``
#: resolves through this finder instead of the filesystem.
VIRTUAL_ROOTS: Set[str] = {
    "app",
    "app.core",
    "app.db",
    "app.db.oper",
    "app.sdk",
    "app.schemas",
    "app.utils",
    "app.helper",
    "app.chain",
    "app.runtime",
    "app.plugins",
    "app.application",
    "app.adapters",
    "app.domain",
    "app.foundation",
    "app.modules",
    "app.agent",
    "app.workflow",
}


def _package_parents() -> Set[str]:
    """
    Registered legacy names that act as parents of other registered names.

    ``app.plugins`` (parent of ``app.plugins._PluginBase`` and of the hosted
    plugin package), ``app.schemas`` (parent of ``app.schemas.types`` and
    ``app.schemas.message``), ``app.sdk.plugin`` (parent of
    ``app.sdk.plugin.base``) and ``app.core.config`` (parent of
    ``app.core.config.settings``) must import as packages even though their
    content is aliased to a single shim module.
    """
    parents: Set[str] = set()
    for name in list(MODULE_ALIASES) + list(SYMBOL_ALIASES):
        head, _, _ = name.rpartition(".")
        while head:
            parents.add(head)
            head, _, _ = head.rpartition(".")
    return parents


@dataclass
class _FinderState:
    plugin_root: Optional[str] = None
    plugin_package: Optional[str] = None
    plugin_entry: Optional[str] = None


class LegacyImportFinder(importlib.abc.MetaPathFinder):
    """Routes legacy ``app.*`` imports per the curated tables above."""

    def __init__(self) -> None:
        self._state = _FinderState()

    # ------------------------------------------------------------------ #

    def configure_plugin_package(
        self, plugin_root: str, plugin_package: str, entry: str = "__init__.py"
    ) -> None:
        """
        Declare the physical package directory of the plugin being hosted.

        ``app.plugins.<plugin_package>`` then resolves to that directory via
        the standard ``SourceFileLoader`` instead of being blocked, so a
        plugin package that uses intra-package absolute imports keeps working.
        """
        self._state.plugin_root = plugin_root
        self._state.plugin_package = plugin_package
        self._state.plugin_entry = entry

    # ------------------------------------------------------------------ #

    def find_spec(
        self,
        fullname: str,
        path: Optional[Sequence[str]] = None,
        target: Optional[_t.ModuleType] = None,
    ) -> Optional[importlib.machinery.ModuleSpec]:
        """Return a spec for any ``app``-rooted name the tables cover."""
        if fullname != "app" and not fullname.startswith("app."):
            return None

        # plugin physical package (e.g. app.plugins.MyPlugin)
        plugin_spec = self._find_plugin_package(fullname, path)
        if plugin_spec is not None:
            return plugin_spec

        # A legacy alias that is also the parent of another registered path
        # must behave as a package (CPython refuses submodules of a module
        # without ``__path__``), so it gets the virtual-package treatment
        # with eager attribute copy from its shim target.
        if fullname in _package_parents():
            return self._virtual_package_spec(fullname)

        alias = MODULE_ALIASES.get(fullname)
        if alias:
            return importlib.util.spec_from_loader(fullname, _AliasLoader(fullname, alias))

        if fullname in VIRTUAL_ROOTS:
            return self._virtual_package_spec(fullname)

        if fullname in UNSUPPORTED_MODULES:
            return importlib.util.spec_from_loader(
                fullname, _UnsupportedLoader(fullname, UNSUPPORTED_MODULES[fullname])
            )

        if any(fullname == root or fullname.startswith(f"{root}.") for root in VIRTUAL_ROOTS):
            return importlib.util.spec_from_loader(
                fullname,
                _UnsupportedLoader(
                    fullname,
                    "not registered in the compatibility alias table; see packages/compat/README.md",
                ),
            )
        return None

    # ------------------------------------------------------------------ #

    def _find_plugin_package(
        self, fullname: str, path: Optional[Sequence[str]]
    ) -> Optional[importlib.machinery.ModuleSpec]:
        state = self._state
        if not state.plugin_root or not state.plugin_package:
            return None
        declared = f"app.plugins.{state.plugin_package}"
        if fullname != declared and not fullname.startswith(f"{declared}."):
            return None
        from pathlib import Path

        if fullname == declared:
            init_file = Path(state.plugin_root) / (state.plugin_entry or "__init__.py")
        else:
            suffix_parts = fullname[len(declared) + 1 :].split(".")
            base = Path(state.plugin_root).joinpath(*suffix_parts)
            init_file = base / "__init__.py"
            if not init_file.exists():
                init_file = base.with_suffix(".py")
        if not init_file.exists():
            return None
        is_package = init_file.name == "__init__.py"
        loader = importlib.machinery.SourceFileLoader(fullname, str(init_file))
        spec = importlib.util.spec_from_file_location(
            fullname,
            str(init_file),
            loader=loader,
            submodule_search_locations=[str(init_file.parent)] if is_package else None,
        )
        return spec

    @staticmethod
    def _virtual_package_spec(fullname: str) -> importlib.machinery.ModuleSpec:
        loader = _VirtualPackageLoader(fullname)
        spec = importlib.util.spec_from_loader(fullname, loader, is_package=True)
        if spec is not None:
            spec.submodule_search_locations = []
        return spec


class _AliasLoader(importlib.abc.Loader):
    """Bind the legacy name to the already-loaded shim module object."""

    def __init__(self, legacy_name: str, target: str) -> None:
        self._legacy_name = legacy_name
        self._target = target

    def create_module(self, spec: importlib.machinery.ModuleSpec) -> _t.ModuleType:
        try:
            return importlib.import_module(self._target)
        except ImportError as err:  # pragma: no cover - defensive
            raise ImportError(
                f"legacy import {self._legacy_name} targets {self._target!r}: {err}"
            ) from err

    def exec_module(self, module: _t.ModuleType) -> None:
        return None


class _VirtualPackageLoader(importlib.abc.Loader):
    """Empty parent package that still resolves child aliases dynamically."""

    def __init__(self, name: str) -> None:
        self._name = name

    def create_module(self, spec: importlib.machinery.ModuleSpec) -> Optional[_t.ModuleType]:
        return None

    def exec_module(self, module: _t.ModuleType) -> None:
        module.__path__ = []  # type: ignore[attr-defined]
        # ``app.plugins`` doubles as the shim contract module: expose symbols.
        alias = MODULE_ALIASES.get(self._name)
        if alias:
            target = importlib.import_module(alias)
            for attr in getattr(target, "__all__", None) or dir(target):
                if hasattr(target, attr) and not hasattr(module, attr):
                    setattr(module, attr, getattr(target, attr))
        symbols = SYMBOL_ALIASES.get(self._name, {})

        def __getattr__(name: str) -> object:  # noqa: N807 - module protocol
            binding = symbols.get(name)
            if binding:
                target_module = importlib.import_module(binding[0])
                value = getattr(target_module, binding[1])
                setattr(module, name, value)
                return value
            raise AttributeError(f"module {self._name!r} has no attribute {name!r}")

        module.__dict__["__getattr__"] = __getattr__


class _UnsupportedLoader(importlib.abc.Loader):
    """Raise PluginUnsupportedSymbol at import time. Never a silent stub."""

    def __init__(self, name: str, reason: str) -> None:
        self._name = name
        self._reason = reason

    def create_module(self, spec: importlib.machinery.ModuleSpec) -> Optional[_t.ModuleType]:
        return None

    def exec_module(self, module: _t.ModuleType) -> None:
        raise PluginUnsupportedSymbol(
            f"import {self._name}",
            f"{self._reason}; the shim fails loudly instead of stubbing it",
        )


def install_legacy_import_hook() -> LegacyImportFinder:
    """
    Idempotently insert the finder ahead of the standard ``PathFinder``.

    :return: the active finder instance
    """
    for finder in sys.meta_path:
        if getattr(finder, "_bridge_finder", False):
            return finder  # type: ignore[return-value]
    finder = LegacyImportFinder()
    finder._bridge_finder = True  # type: ignore[attr-defined]
    index = next(
        (
            position
            for position, candidate in enumerate(sys.meta_path)
            if candidate is importlib.machinery.PathFinder
        ),
        len(sys.meta_path),
    )
    sys.meta_path.insert(index, finder)
    return finder


def uninstall_legacy_import_hook() -> None:
    """Remove the finder (test isolation helper)."""
    sys.meta_path[:] = [
        finder for finder in sys.meta_path if not getattr(finder, "_bridge_finder", False)
    ]
