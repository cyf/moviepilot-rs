"""
``app.log`` replacement.

The protocol captures plugin stderr into a bounded per-plugin log, so the
``log.logger`` is a stdlib logger writing to
stderr. Nothing is sent over the protocol: the host owns the log file.
"""

from __future__ import annotations

import logging
import sys
from typing import Optional

__all__ = ["LogWrapper", "log", "get_logger"]

_CONFIGURED = False


def _configure() -> logging.Logger:
    global _CONFIGURED
    logger = logging.getLogger("moviepilot.plugin")
    if not _CONFIGURED:
        handler = logging.StreamHandler(sys.stderr)
        handler.setFormatter(
            logging.Formatter(
                fmt="%(asctime)s %(levelname)s [%(name)s] %(message)s",
                datefmt="%Y-%m-%d %H:%M:%S",
            )
        )
        logger.addHandler(handler)
        logger.setLevel(logging.INFO)
        logger.propagate = False
        _CONFIGURED = True
    return logger


class LogWrapper:
    """``log.logger.info(...)`` and the other logger methods."""

    def __init__(self) -> None:
        self._logger = _configure()

    @property
    def logger(self) -> logging.Logger:
        """The stdlib logger bound to the session stderr stream."""
        return self._logger

    def get_logger(self, name: Optional[str] = None) -> logging.Logger:
        """Return a child logger, e.g. for plugin-scoped categories."""
        if not name:
            return self._logger
        return self._logger.getChild(name)

    # Convenience passthroughs used by some plugins (``log.info(...)``).
    def debug(self, msg: str, *args: object) -> None:
        self._logger.debug(msg, *args)

    def info(self, msg: str, *args: object) -> None:
        self._logger.info(msg, *args)

    def warning(self, msg: str, *args: object) -> None:
        self._logger.warning(msg, *args)

    def error(self, msg: str, *args: object) -> None:
        self._logger.error(msg, *args)

    def exception(self, msg: str, *args: object) -> None:
        self._logger.exception(msg, *args)


def get_logger(name: Optional[str] = None) -> logging.Logger:
    """Module-level logger helper."""
    logger = _configure()
    return logger if not name else logger.getChild(name)


#: Singleton for ``from app.log import log``.
log = LogWrapper()
