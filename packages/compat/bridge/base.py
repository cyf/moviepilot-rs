"""
``_PluginBase`` compatibility base class.

Class attributes, overridable hooks, and instance members
(``chain``, ``eventmanager``, ``plugindata``, ``systemconfig``,
``systemmessage``) are available to plugins. Data and config access is
backed by reverse ``$/call`` and ``$/notify`` through the session bridge
instead of a local database.

Engine operations that no session host answers raise a clear
:class:`bridge.errors.PluginHostError` from the transport; symbols
with no mapping at all raise
:class:`bridge.errors.PluginUnsupportedSymbol`. Neither ever
returns a silent stub.
"""

from __future__ import annotations

from abc import ABCMeta, abstractmethod
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple, Union

from .chain import PluginChain
from .config import settings
from .data import PluginDataOper, PluginInstanceOper, SystemConfigOper
from .errors import PluginError, PluginUnsupportedSymbol
from .events import eventmanager
from .log import log  # re-exported for plugins that read `app.plugins.log`
from .schemas import Message, MessageType, NotificationChannel, to_json

__all__ = ["PluginChain", "_PluginBase", "log"]


class _MessageHelper:
    """``systemmessage`` stand-in: forwards engine messages to ``$/notify``."""

    def sendMessageType(self, title: str, text: str, mtype: Any = None) -> Any:  # noqa: N802 - legacy spelling
        from .context import require_bridge

        return require_bridge().notify(title=title, text=text, channel=None)

    def sendmessage(self, title: str, text: str, **kwargs: Any) -> Any:
        return self.sendMessageType(title, text)


class _PluginBase(metaclass=ABCMeta):
    """
    Plugin contract base class for v2 and v3 plugins.

    Overridable hooks: ``init_plugin``, ``get_state``, ``get_form``,
    ``get_page``, ``get_api``, ``get_command``, ``get_service``,
    ``get_module``, ``get_actions``, ``get_dashboard``,
    ``get_dashboard_meta``, ``get_render_mode``, ``get_sidebar_nav``,
    ``stop_service``, ``close``.
    Service accessors: ``get_config``, ``update_config``, ``get_data``,
    ``save_data``, ``del_data``, ``get_data_path``, ``post_message``.
    """

    # 插件名称
    plugin_name: Optional[str] = ""
    # 插件描述
    plugin_desc: Optional[str] = ""
    # 插件图标
    plugin_icon: Optional[str] = ""
    # 插件版本
    plugin_version: Optional[str] = ""
    # 插件标签
    plugin_label: Optional[str] = ""
    # 插件作者
    plugin_author: Optional[str] = ""
    # 作者主页
    plugin_author_url: Optional[str] = ""
    # 插件配置项ID前缀
    plugin_config_prefix: Optional[str] = ""
    # 插件顺序
    plugin_order: Optional[int] = 9999
    # 认证级别
    auth_level: int = 0
    # 是否为插件分身
    is_clone: bool = False

    def __init__(self) -> None:
        """Create the chain entry and reverse-call-backed data accessors."""
        # 插件数据
        self.plugindata = PluginDataOper()
        # 处理链
        self.chain = PluginChain()
        # 系统配置
        self.systemconfig = SystemConfigOper()
        # 插件实例配置（仅供 get_config/update_config 使用）
        self._plugininstance = PluginInstanceOper()
        # 系统消息
        self.systemmessage = _MessageHelper()
        # 事件管理器
        self.eventmanager = eventmanager

    # ------------------------------------------------------------------ #
    # lifecycle hooks (overridable by plugins)
    # ------------------------------------------------------------------ #

    @abstractmethod
    def init_plugin(self, config: Optional[Dict[str, Any]] = None) -> None:
        """生效配置信息。"""

    @abstractmethod
    def get_state(self) -> bool:
        """获取插件运行状态。"""

    @abstractmethod
    def get_form(self) -> Tuple[Optional[List[Dict[str, Any]]], Dict[str, Any]]:
        """拼装插件配置页面。"""

    @abstractmethod
    def get_page(self) -> Optional[List[Dict[str, Any]]]:
        """拼装插件详情页面。"""

    @abstractmethod
    def get_api(self) -> List[Dict[str, Any]]:
        """注册插件API。"""

    @staticmethod
    def get_command() -> Optional[List[Dict[str, Any]]]:
        """注册插件远程命令。"""

    def get_service(self) -> Optional[List[Dict[str, Any]]]:
        """注册插件公共服务。"""
        return None

    def get_module(self) -> Optional[Dict[str, Any]]:
        """获取插件模块声明。"""
        return None

    def get_actions(self) -> Optional[List[Dict[str, Any]]]:
        """获取插件工作流动作。"""
        return None

    def get_dashboard(
        self, key: str, **kwargs: Any
    ) -> Optional[Tuple[Dict[str, Any], Dict[str, Any], Optional[List[Dict[str, Any]]]]]:
        """获取插件仪表盘页面。"""
        return None

    def get_dashboard_meta(self) -> Optional[List[Dict[str, str]]]:
        """获取插件仪表盘元信息。"""
        return None

    def get_render_mode(self) -> Tuple[str, Optional[str]]:
        """获取插件渲染模式。"""
        return "vuetify", None

    def get_sidebar_nav(self) -> Optional[List[Dict[str, Any]]]:
        """获取插件页面侧边栏导航。"""
        return None

    @abstractmethod
    def stop_service(self) -> None:
        """停止插件。"""

    def close(self) -> None:
        """保留插件资源释放钩子。"""
        return None

    # ------------------------------------------------------------------ #
    # identity helper
    # ------------------------------------------------------------------ #

    def get_name(self) -> Optional[str]:
        """获取插件名称。"""
        return self.plugin_name

    @staticmethod
    def is_call_cancelled() -> bool:
        """
        协作式取消检查：当前宿主调用是否已被 ``$/cancel`` 取消。

        长耗时插件代码可在循环中轮询本方法，尽早放弃被取消的工作。
        """
        from .context import current_call_cancelled

        return current_call_cancelled()

    # ------------------------------------------------------------------ #
    # configuration
    # ------------------------------------------------------------------ #

    def update_config(
        self, config: Dict[str, Any], plugin_id: Optional[str] = None
    ) -> Optional[bool]:
        """更新配置信息（``$/call save_plugin_configuration``）。"""
        if not plugin_id:
            plugin_id = self.__class__.__name__
        # Classify password controls before the first reverse write, including
        # self-saves made by init_plugin before any desktop opens the form.
        # This is an ordinary local hook call, never a reentrant session RPC.
        if getattr(self, "_resolving_configuration_schema", False):
            raise PluginError("get_form must not call update_config while classifying credentials")
        self._resolving_configuration_schema = True
        try:
            form = self.get_form()
            if not isinstance(form, (tuple, list)) or len(form) != 2:
                raise PluginError("get_form must return elements and defaults before settings can be saved")
            schema = to_json(form[0] if form[0] is not None else [])
        finally:
            self._resolving_configuration_schema = False
        return self._plugininstance.save_config_data(
            instance_id=plugin_id,
            source_plugin_id=plugin_id,
            config_data=config,
            configuration_schema=schema,
        )

    def get_config(self, plugin_id: Optional[str] = None) -> Any:
        """获取配置信息（``$/call plugin_configuration``）。"""
        if not plugin_id:
            plugin_id = self.__class__.__name__
        return self._plugininstance.get_config_data(plugin_id)

    # ------------------------------------------------------------------ #
    # plugin data
    # ------------------------------------------------------------------ #

    def get_data(self, key: Optional[str] = None, plugin_id: Optional[str] = None) -> Any:
        """获取插件数据（``$/call plugin_data_get``）。"""
        if not plugin_id:
            plugin_id = self.__class__.__name__
        return self.plugindata.get_data(plugin_id, key)

    async def async_get_data(
        self, key: Optional[str] = None, plugin_id: Optional[str] = None
    ) -> Any:
        """异步获取插件数据。"""
        return self.get_data(key, plugin_id)

    def save_data(self, key: str, value: Any, plugin_id: Optional[str] = None) -> None:
        """保存插件数据（``$/call plugin_data_save``）。"""
        if not plugin_id:
            plugin_id = self.__class__.__name__
        self.plugindata.save(plugin_id, key, value)

    async def async_save_data(self, key: str, value: Any, plugin_id: Optional[str] = None) -> None:
        """异步保存插件数据。"""
        self.save_data(key, value, plugin_id)

    def del_data(self, key: str, plugin_id: Optional[str] = None) -> Any:
        """删除插件数据（``$/call plugin_data_del``）。"""
        if not plugin_id:
            plugin_id = self.__class__.__name__
        return self.plugindata.del_data(plugin_id, key)

    def get_data_path(self, plugin_id: Optional[str] = None) -> Path:
        """获取插件数据保存目录（会话私有数据目录，本地即可安全创建）。"""
        if not plugin_id:
            plugin_id = self.__class__.__name__
        data_path: Path = Path(settings.PLUGIN_DATA_PATH) / f"{plugin_id}"
        if not data_path.exists():
            data_path.mkdir(parents=True)
        return data_path

    # ------------------------------------------------------------------ #
    # messaging
    # ------------------------------------------------------------------ #

    def post_message(
        self,
        channel: Optional[NotificationChannel] = None,
        mtype: Optional[MessageType] = None,
        title: Optional[str] = None,
        text: Optional[str] = None,
        image: Optional[str] = None,
        link: Optional[str] = None,
        userid: Optional[str] = None,
        username: Optional[str] = None,
        **kwargs: Any,
    ) -> None:
        """发送消息通知（``$/notify``），沿用宿主通知路由。"""
        if not link:
            link = settings.MP_DOMAIN(f"#/plugins?tab=installed&id={self.__class__.__name__}")
        self.chain.post_message(
            Message(
                channel=channel,
                mtype=mtype,
                title=title,
                text=text,
                image=image,
                link=link,
                userid=userid,
                username=username,
                extra=to_json(kwargs) if kwargs else {},
            )
        )

    # ------------------------------------------------------------------ #
    # explicitly unsupported surface
    # ------------------------------------------------------------------ #

    def get_database(self, plugin_id: Optional[str] = None) -> Any:
        """插件自有数据库尚未由引擎提供。"""
        raise PluginUnsupportedSymbol(
            "_PluginBase.get_database",
            "the Rust engine does not yet expose plugin-scoped database handles",
        )

    def get_agent_pets(self) -> Optional[List[Dict[str, Any]]]:
        """Agent 助手形象声明超出会话协议范围。"""
        raise PluginUnsupportedSymbol("_PluginBase.get_agent_pets")

    def get_media_source(self) -> Optional[List[Dict[str, Any]]]:
        """媒体数据源注册超出会话协议范围。"""
        raise PluginUnsupportedSymbol("_PluginBase.get_media_source")

    def get_auth_providers(self) -> Optional[List[Dict[str, Any]]]:
        """登录认证入口注册超出会话协议范围。"""
        raise PluginUnsupportedSymbol("_PluginBase.get_auth_providers")

    def get_agent_tools(self) -> Optional[List[Any]]:
        """智能体工具注册超出会话协议范围。"""
        raise PluginUnsupportedSymbol("_PluginBase.get_agent_tools")

    def get_database_models(self) -> Optional[List[Any]]:
        """插件数据库模型声明超出会话协议范围。"""
        raise PluginUnsupportedSymbol("_PluginBase.get_database_models")

    def get_database_migrations(self) -> Optional[Union[str, Path]]:
        """插件数据库迁移超出会话协议范围。"""
        raise PluginUnsupportedSymbol("_PluginBase.get_database_migrations")
