"""
Cloud Notify - a notification plugin fixture.

Written against legacy imports only (``app.plugins``,
``app.core.config``, ``app.core.event``, ``app.log``,
``app.schemas.types``, ``app.db.oper.plugindata``); it contributes a
configuration form, a remote command, a scheduled service, an API route and
user notifications, and it persists data through ``save_data``/``get_data``.
The compat session drives it through the ``plugin.*`` methods.
"""

from typing import Any, Dict, List, Optional, Tuple

from app.core.config import settings
from app.core.event import Event, eventmanager
from app.db.oper.plugindata import PluginDataOper
from app.log import log
from app.plugins import _PluginBase
from app.schemas.types import (
    EventType,
    Message,
    MessageType,
    NotificationChannel,
)


class CloudNotify(_PluginBase):
    # 插件名称
    plugin_name = "Cloud Notify"
    # 插件描述
    plugin_desc = "Pushes download notifications to the cloud endpoint."
    # 插件图标
    plugin_icon = "mdi-cloud"
    # 插件版本
    plugin_version = "1.2.0"
    # 插件标签
    plugin_label = "通知"
    # 插件作者
    plugin_author = "example"
    # 作者主页
    plugin_author_url = "https://example.com/cloudnotify"
    # 插件配置项ID前缀
    plugin_config_prefix = "cloudnotify_"
    # 插件顺序
    plugin_order = 500
    # 认证级别
    auth_level = 1
    # 是否为插件分身
    is_clone = False

    def __init__(self) -> None:
        super().__init__()
        self.__enabled = False
        self.__token = ""
        self.__channel = NotificationChannel.Web
        self.__plugindata = PluginDataOper()

    def init_plugin(self, config: Optional[Dict[str, Any]] = None) -> None:
        """生效配置信息，记录一次初始化并通知宿主。"""
        config = config or {}
        self.__enabled = bool(config.get("ENABLED"))
        self.__token = str(config.get("TOKEN") or "")
        count = int(self.get_data("init_count") or 0) + 1
        self.save_data("init_count", count)
        # 旧版直接操作数据表的方式同样可用（同一个 $/call 后端）
        self.__plugindata.save(self.__class__.__name__, "last_init_by_oper", count)
        log.logger.info(
            "Cloud Notify initialized, data path=%s version=%s",
            settings.PLUGIN_DATA_PATH,
            settings.MOVIEPILOT_VERSION,
        )
        self.post_message(
            mtype=MessageType.Plugin,
            title="Cloud Notify",
            text="插件初始化完成",
        )

    def get_state(self) -> bool:
        return self.__enabled and bool(self.__token)

    @staticmethod
    def get_command() -> List[Dict[str, Any]]:
        return [
            {
                "cmd": "/cloudnotify",
                "event": EventType.PluginAction,
                "desc": "手动触发云端通知",
                "category": "通知",
                "data": {"action": "cloudnotify.sync"},
            }
        ]

    def get_service(self) -> List[Dict[str, Any]]:
        return [
            {
                "id": "cloudnotify-sync",
                "name": "Cloud Sync",
                "trigger": "interval",
                "func": self.sync,
                "kwargs": {"seconds": 3600},
            }
        ]

    def get_api(self) -> List[Dict[str, Any]]:
        return [
            {
                "path": "/cloudnotify/status",
                "endpoint": self.status,
                "methods": ["GET"],
                "auth": "apikey",
                "summary": "云端通知状态",
                "description": "返回插件当前状态",
            }
        ]

    def get_form(self) -> Tuple[List[Dict[str, Any]], Dict[str, Any]]:
        """拼装配置页面。"""
        return [
            {
                "element": [
                    {
                        "component": "v-card",
                        "props": {"class": "mt-3"},
                        "element": [
                            {
                                "component": "v-card-title",
                                "text": "Cloud Notify 配置",
                            },
                            {
                                "component": "v-switch",
                                "label": "启用插件",
                                "id": "ENABLED",
                                "class": "mt-5",
                            },
                            {
                                "component": "v-text-field",
                                "label": "云端令牌",
                                "id": "TOKEN",
                                "type": "text",
                            },
                        ],
                    }
                ]
            }
        ], {
            "ENABLED": False,
            "TOKEN": "",
        }

    def get_page(self) -> List[Dict[str, Any]]:
        """拼装详情页。"""
        return [
            {
                "component": "div",
                "text": "Cloud Notify 运行中",
                "id": "cloudnotify_page",
            }
        ]

    def get_module(self) -> Dict[str, Any]:
        return {"id": "cloudnotify", "title": "Cloud Notify"}

    def get_actions(self) -> List[Dict[str, Any]]:
        return [{"id": "cloudnotify.sync", "title": "Sync cloud state"}]

    def get_dashboard(self, key: str, **kwargs: Any) -> Dict[str, Any]:
        return {"key": key, "state": self.get_state(), "options": kwargs}

    def get_dashboard_meta(self) -> List[Dict[str, str]]:
        return [{"key": "cloudnotify", "title": "Cloud Notify"}]

    def get_render_mode(self) -> Tuple[str, Optional[str]]:
        return "vuetify", None

    def get_sidebar_nav(self) -> List[Dict[str, Any]]:
        return [{"title": "Cloud Notify", "to": "/cloudnotify"}]

    def sync(self) -> None:
        """定时服务入口（引擎调度，通过 descriptor 中的句柄引用）。"""
        log.logger.info("Cloud Sync tick")

    def status(self) -> Dict[str, Any]:
        """API 端点入口。"""
        return {
            "state": self.get_state(),
            "channel": str(self.__channel),
            # Legacy get_config() returns the plain values mapping. Keeping it
            # in this fixture catches accidental leakage of the native
            # revisioned configuration envelope into the Python adapter.
            "config": self.get_config(),
        }

    @eventmanager.register(EventType.DownloadAdded)
    def _on_download_added(self, event: Event) -> None:
        """下载添加事件 -> 持久化事件数据。"""
        self.save_data("last_download", event.event_data)

    @eventmanager.register(EventType.TransferComplete)
    def _on_transfer_complete(self, event: Event) -> None:
        """整理完成事件 -> 发送一条消息通知。"""
        self.chain.post_message(
            Message(
                mtype=MessageType.Organize,
                title="Cloud Notify",
                text="整理完成，已同步云端",
            )
        )

    @eventmanager.register(EventType.SubscribeComplete)
    async def _on_subscribe_complete(self, event: Event) -> None:
        """异步事件处理器：订阅完成 -> 记录到插件数据。"""
        import asyncio

        await asyncio.sleep(0)
        self.save_data("last_subscribe", event.event_data)

    def stop_service(self) -> None:
        """停止插件服务。"""
        self.__enabled = False
        log.logger.info("Cloud Notify stopped")
