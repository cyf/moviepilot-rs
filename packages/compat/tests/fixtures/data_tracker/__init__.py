"""
Data Tracker - a stateful plugin fixture.

Uses persistent ``get_data``/``save_data`` state, a ``self.chain`` resource
search (reverse ``$/call``), an interval service, and a deliberately slow
``get_page`` that cooperates with ``$/cancel``. Its ``get_command`` imports a
legacy helper the shim cannot back, proving unsupported symbols surface as
``PluginUnsupportedSymbol`` errors instead of silent stubs.
"""

import time
from typing import Any, Dict, List, Optional, Tuple

from app.core.event import Event, eventmanager
from app.log import log
from app.plugins import _PluginBase
from app.schemas.types import EventType


class DataTracker(_PluginBase):
    plugin_name = "Data Tracker"
    plugin_desc = "Counts initializations and tracks downloads via plugin data."
    plugin_icon = "mdi-chart-line"
    plugin_version = "0.3.1"
    plugin_label = "统计"
    plugin_author = "example"
    plugin_author_url = "https://example.com/datatracker"
    plugin_config_prefix = "datatracker_"
    plugin_order = 900
    auth_level = 0
    is_clone = False

    def __init__(self) -> None:
        super().__init__()
        self.__enabled = True
        self.__last_resources: List[Any] = []

    def init_plugin(self, config: Optional[Dict[str, Any]] = None) -> None:
        config = config or {}
        self.__enabled = bool(config.get("ENABLED", True))
        count = int(self.get_data("count") or 0) + 1
        self.save_data("count", count)
        self.systemconfig.set("DataTracker", {"initializations": count})
        self.systemconfig.set_value("DataTracker", "enabled", self.__enabled)
        # 通过处理链搜索资源（反向 $/call 到引擎 search 操作）
        self.__last_resources = self.chain.search_torrents("example query") or []
        log.logger.info("Data Tracker init #%d, %d resources", count, len(self.__last_resources))

    def get_state(self) -> bool:
        return self.__enabled

    def get_form(self) -> Tuple[List[Dict[str, Any]], Dict[str, Any]]:
        return [
            {
                "element": [
                    {
                        "component": "v-switch",
                        "label": "启用统计",
                        "id": "ENABLED",
                    }
                ]
            }
        ], {"ENABLED": True}

    def get_page(self) -> List[Dict[str, Any]]:
        """详情页：模拟慢渲染，协作式响应 $/cancel。"""
        deadline = time.monotonic() + 3.0
        while time.monotonic() < deadline:
            if self.is_call_cancelled():
                return [{"component": "div", "text": "cancelled"}]
            time.sleep(0.05)
        return [
            {
                "component": "v-card",
                "props": {"title": f"tracked {self.get_data('count')}"},
            }
        ]

    def get_api(self) -> List[Dict[str, Any]]:
        return [
            {
                "path": "/datatracker/count",
                "endpoint": self.count,
                "methods": ["GET"],
                "summary": "初始化次数",
                "description": "返回插件初始化次数",
            }
        ]

    def get_command(self) -> List[Dict[str, Any]]:
        """故意使用引擎尚无对应操作的旧符号（必须报 PluginUnsupportedSymbol）。"""
        from app.utils.string import StringUtils  # noqa: F401 - unsupported on purpose

        return [{"cmd": "/track", "event": EventType.PluginAction, "desc": "统计", "data": {}}]

    def get_service(self) -> List[Dict[str, Any]]:
        return [
            {
                "id": "datatracker-refresh",
                "name": "Tracker Refresh",
                "trigger": "interval",
                "func": self.refresh,
                "kwargs": {"seconds": 300},
            }
        ]

    def refresh(self) -> None:
        self.__last_resources = self.chain.search_torrents("example query") or []

    def count(self) -> Dict[str, Any]:
        return {"count": self.get_data("count")}

    @eventmanager.register(EventType.DownloadAdded)
    def _on_download(self, event: Event) -> None:
        title = str((event.event_data or {}).get("title", ""))
        tracked = list(self.get_data("titles") or [])
        tracked.append(title)
        self.save_data("titles", tracked)

    def stop_service(self) -> None:
        self.__enabled = False
