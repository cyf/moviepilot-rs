"""
Python SDK compatibility (``bridge``).

A standard-library-only Python 3.10+ shim that hosts unmodified v2/v3
plugins as persistent session processes over the engine's native plugin
session protocol. The session entry point is ``bridge.host`` (spawned as
``python -I -u host.py``).

Public surface used by plugin-facing modules:

* :class:`base._PluginBase` - plugin base class
* :class:`chain.PluginChain` - ``$/call`` service facade
* :class:`events.EventManager` - ``@eventmanager.register`` registry
* :func:`imports.install_legacy_import_hook` - legacy ``app.*`` finder
* :class:`errors.PluginUnsupportedSymbol` - loud failure for unsupported symbols
"""

from __future__ import annotations

__version__ = "0.0.1-beta.4"
__all__ = ["__version__"]
