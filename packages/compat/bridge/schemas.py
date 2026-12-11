"""
Standard-library schema enums and a few light schema objects. Enum names
and values stay stable so comparisons such as
``value == SystemConfigKey.RssSites`` and JSON round-trips keep working.

Symbols defined only on pydantic models are absent; importing them raises
``PluginUnsupportedSymbol`` through the import finder
(``bridge.imports``), never silently.

Engine event subscription names (``download_completed`` and friends) are
mapped onto ``EventType`` values in :data:`EVENT_SUBSCRIPTION_ALIASES`
in both directions.
"""

from __future__ import annotations

from dataclasses import dataclass, field
from enum import Enum
from typing import Any, Dict, List, Optional, Tuple

__all__ = [
    "ChainEventType",
    "CommingMessage",
    "ContentType",
    "DownloadTaskState",
    "DownloaderType",
    "EVENT_SUBSCRIPTION_ALIASES",
    "EventType",
    "IncomingMessage",
    "MediaImageType",
    "MediaRecognizeType",
    "MediaSource",
    "MediaType",
    "Message",
    "MessageChannel",
    "MessageType",
    "ModuleType",
    "NameValueEnum",
    "NotificationChannel",
    "NotificationType",
    "OtherModulesType",
    "ProgressKey",
    "ReplyMode",
    "ScrapingMetadata",
    "ScrapingPolicy",
    "ScrapingTarget",
    "ServiceInfo",
    "SortType",
    "StorageSchema",
    "SystemConfigKey",
    "TorrentQueryStatus",
    "TorrentStatus",
    "UserConfigKey",
    "to_json",
]


class ReplyMode(str, Enum):
    DISPATCH = "dispatch"
    CAPTURE_ONLY = "capture_only"


class MediaType(Enum):
    MOVIE = "电影"
    TV = "电视剧"
    MUSIC = "音乐"
    COLLECTION = "系列"
    UNKNOWN = "未知"

    @staticmethod
    def from_agent(key: str) -> Optional["MediaType"]:
        _map = {"movie": MediaType.MOVIE, "tv": MediaType.TV, "music": MediaType.MUSIC}
        return _map.get(key.strip().lower() if key else "")

    def to_agent(self) -> str:
        return {
            MediaType.MOVIE: "movie",
            MediaType.TV: "tv",
            MediaType.MUSIC: "music",
        }.get(self, self.value)


class MediaSource(str, Enum):
    TMDB = "themoviedb"
    Douban = "douban"
    Bangumi = "bangumi"
    AniList = "anilist"
    IMDb = "imdb"
    TVDB = "tvdb"
    MusicBrainz = "musicbrainz"
    TheAudioDB = "theaudiodb"
    DoubanMusic = "doubanmusic"

    def __str__(self) -> str:
        return self.value


class SortType(Enum):
    TIME = "time"
    COUNT = "count"
    RATING = "rating"


class TorrentStatus(Enum):
    TRANSFER = "可转移"
    DOWNLOADING = "下载中"


class TorrentQueryStatus(Enum):
    ALL = "all"
    TRANSFER = "transfer"
    DOWNLOADING = "downloading"
    COMPLETED = "completed"
    PAUSED = "paused"


class DownloadTaskState(Enum):
    DOWNLOADING = "downloading"
    PAUSED = "paused"
    COMPLETED = "completed"


class EventType(Enum):
    PluginReload = "plugin.reload"
    PluginAction = "plugin.action"
    PluginTriggered = "plugin.triggered"
    CommandExcute = "command.excute"
    SiteDeleted = "site.deleted"
    SiteUpdated = "site.updated"
    SiteRefreshed = "site.refreshed"
    TransferComplete = "transfer.complete"
    TransferFailed = "transfer.failed"
    SubtitleTransferComplete = "transfer.subtitle.complete"
    SubtitleTransferFailed = "transfer.subtitle.failed"
    AudioTransferComplete = "transfer.audio.complete"
    AudioTransferFailed = "transfer.audio.failed"
    DownloadAdded = "download.added"
    HistoryDeleted = "history.deleted"
    DownloadFileDeleted = "downloadfile.deleted"
    DownloadDeleted = "download.deleted"
    UserMessage = "user.message"
    WebhookMessage = "webhook.message"
    NoticeMessage = "notice.message"
    SubscribeAdded = "subscribe.added"
    SubscribeModified = "subscribe.modified"
    SubscribeDeleted = "subscribe.deleted"
    SubscribeComplete = "subscribe.complete"
    SystemError = "system.error"
    MetadataScrape = "metadata.scrape"
    ModuleReload = "module.reload"
    ConfigChanged = "config.updated"
    MessageAction = "message.action"
    WorkflowExecute = "workflow.execute"
    AgentTokensUsage = "agent.tokens.usage"


class ChainEventType(Enum):
    PluginDataReset = "plugin.data.reset"
    NameRecognize = "name.recognize"
    MusicNameRecognize = "music.name.recognize"
    MediaRecognize = "media.recognize"
    MusicMediaRecognize = "music.media.recognize"
    AuthVerification = "auth.verification"
    AuthIntercept = "auth.intercept"
    CommandRegister = "command.register"
    TransferRename = "transfer.rename"
    TransferRenameBuild = "transfer.rename.build"
    TransferIntercept = "transfer.intercept"
    TransferOverwriteCheck = "transfer.overwrite.check"
    ResourceSelection = "resource.selection"
    ResourceDownload = "resource.download"
    DiscoverSource = "discover.source"
    MediaRecognizeConvert = "media.recognize.convert"
    RecommendSource = "recommend.source"
    WorkflowExecution = "workflow.execution"
    StorageOperSelection = "storage.operation"
    AgentLLMProvider = "agent.llm.provider"
    SubscribeEpisodesRefresh = "subscribe.episodes.refresh"
    SubscribeCompletionCheck = "subscribe.completion.check"


#: Host subscription name <-> EventType value, both directions.
EVENT_SUBSCRIPTION_ALIASES: Dict[str, str] = {
    "download_completed": "download.added",
    "files_organized": "transfer.complete",
    "subscription_completed": "subscribe.complete",
    "site_refreshed": "site.refreshed",
    "media_server_webhook": "webhook.message",
}


class SystemConfigKey(Enum):
    Downloaders = "Downloaders"
    MediaServers = "MediaServers"
    Notifications = "Notifications"
    NotificationSwitchs = "NotificationSwitchs"
    Directories = "Directories"
    MountedLocalDiskDeleteEmptyDirs = "MountedLocalDiskDeleteEmptyDirs"
    Storages = "Storages"
    IndexerSites = "IndexerSites"
    RssSites = "RssSites"
    CustomReleaseGroups = "CustomReleaseGroups"
    Customization = "Customization"
    CustomIdentifiers = "CustomIdentifiers"
    EpisodeFormatRuleTable = "EpisodeFormatRuleTable"
    TransferExcludeWords = "TransferExcludeWords"
    TorrentsPriority = "TorrentsPriority"
    CustomFilterRules = "CustomFilterRules"
    UserFilterRuleGroups = "UserFilterRuleGroups"
    SearchFilterRuleGroups = "SearchFilterRuleGroups"
    SubscribeFilterRuleGroups = "SubscribeFilterRuleGroups"
    SubscribeSearchStrategy = "SubscribeSearchStrategy"
    SubscribeDefaultParams = "SubscribeDefaultParams"
    BestVersionFilterRuleGroups = "BestVersionFilterRuleGroups"
    SubscribeReport = "SubscribeReport"
    UserCustomCSS = "UserCustomCSS"
    UserInstalledPlugins = "UserInstalledPlugins"
    PluginInstances = "PluginInstances"
    PluginInstancesImported = "PluginInstancesImported"
    PluginFolders = "PluginFolders"
    DefaultMovieSubscribeConfig = "DefaultMovieSubscribeConfig"
    DefaultTvSubscribeConfig = "DefaultTvSubscribeConfig"
    DefaultMusicSubscribeConfig = "DefaultMusicSubscribeConfig"
    UserSiteAuthParams = "UserSiteAuthParams"
    FollowSubscribers = "FollowSubscribers"
    NotificationSendTime = "NotificationSendTime"
    AIAgentConfig = "AIAgentConfig"
    GithubAuth = "GithubAuth"
    AIAgentMcpServers = "AIAgentMcpServers"
    NotificationTemplates = "NotificationTemplates"
    NotificationClearBefore = "NotificationClearBefore"
    ScrapingSwitchs = "ScrapingSwitchs"
    PluginInstallReport = "PluginInstallReport"
    UgreenSessionCache = "UgreenSessionCache"
    MediaRecognizeShareCount = "MediaRecognizeShareCount"
    MediaClassificationPolicy = "MediaClassificationPolicy"


class ProgressKey(Enum):
    Search = "search"
    FileTransfer = "filetransfer"
    BatchRename = "batchrename"


class MediaImageType(Enum):
    Poster = "poster_path"
    Backdrop = "backdrop_path"


class MessageType(Enum):
    Download = "资源下载"
    Organize = "整理入库"
    Subscribe = "订阅"
    SiteMessage = "站点"
    MediaServer = "媒体服务器"
    Manual = "手动处理"
    Plugin = "插件"
    Agent = "智能体"
    Other = "其它"


class ContentType(str, Enum):
    SubscribeAdded = "subscribeAdded"
    SubscribeComplete = "subscribeComplete"
    OrganizeSuccess = "organizeSuccess"
    DownloadAdded = "downloadAdded"


class NotificationChannel(Enum):
    Wechat = "微信"
    Feishu = "飞书"
    WechatClawBot = "微信ClawBot"
    Telegram = "Telegram"
    Slack = "Slack"
    Discord = "Discord"
    DingTalk = "钉钉"
    SynologyChat = "SynologyChat"
    VoceChat = "VoceChat"
    Web = "Web"
    WebAgent = "WebAgent"
    WebPush = "WebPush"
    QQ = "QQ"


class DownloaderType(Enum):
    Qbittorrent = "Qbittorrent"
    Transmission = "Transmission"
    Rtorrent = "Rtorrent"


class MediaServerType(Enum):
    Emby = "Emby"
    ZSpace = "ZSpace"
    Jellyfin = "Jellyfin"
    Plex = "Plex"
    TrimeMedia = "TrimeMedia"
    Ugreen = "Ugreen"
    Navidrome = "Navidrome"
    Vyo = "Vyo"


class MediaRecognizeType(Enum):
    Douban = "豆瓣"
    TMDB = "TheMovieDb"
    TVDB = "TheTvDb"
    Bangumi = "Bangumi"
    AniList = "AniList"
    IMDb = "IMDb"
    MusicBrainz = "MusicBrainz"
    TheAudioDB = "TheAudioDB"


class UserConfigKey(Enum):
    Dashboard = "Dashboard"
    AgentPet = "AgentPet"


class StorageSchema(Enum):
    Local = "local"
    Alipan = "alipan"
    U115 = "u115"
    Rclone = "rclone"
    Alist = "alist"
    AlistGo = "alistgo"
    SMB = "smb"


class ModuleType(Enum):
    Downloader = "downloader"
    MediaServer = "mediaserver"
    Notification = "notification"
    MediaRecognize = "mediarecognize"
    Indexer = "indexer"
    Other = "other"


class OtherModulesType(Enum):
    Subtitle = "站点字幕"
    Fanart = "Fanart"
    FileManager = "文件整理"
    Filter = "过滤器"
    Indexer = "站点索引"
    PostgreSQL = "PostgreSQL"
    Redis = "Redis"
    ListenBrainz = "ListenBrainz"
    Lrclib = "LRCLIB"
    Amll = "AMLL TTML"
    AcoustId = "AcoustID"


class NameValueEnum(Enum):
    """Upstream base enum that accepts member names case-insensitively."""

    @classmethod
    def _missing_(cls, value: object) -> Optional["NameValueEnum"]:
        if isinstance(value, str):
            for member in cls:
                if member.name.lower() == value.lower() or member.value == value:
                    return member
        return None


class ScrapingPolicy(NameValueEnum):
    MISSINGONLY = "仅缺失"
    SKIP = "跳过"
    OVERWRITE = "覆盖"
    UPGRADE = "质量升级"


class ScrapingTarget(NameValueEnum):
    MOVIE = "电影"
    TV = "电视剧"
    SEASON = "季"
    EPISODE = "集"
    MUSIC = "音乐"


class ScrapingMetadata(NameValueEnum):
    NFO = "NFO"
    POSTER = "海报"
    BACKDROP = "背景图"
    LOGO = "Logo"
    BANNER = "横幅图"
    THUMB = "缩略图"
    DISC = "光盘图"
    CLEARART = "透明艺术图"
    LANDSCAPE = "横版缩略图"
    LYRICS = "歌词"


@dataclass
class Message:
    """Lightweight mirror of ``app.schemas.message.Message`` (stdlib only)."""

    channel: Optional[NotificationChannel] = None
    mtype: Optional[MessageType] = None
    title: Optional[str] = None
    text: Optional[str] = None
    image: Optional[str] = None
    link: Optional[str] = None
    userid: Optional[str] = None
    username: Optional[str] = None
    ctype: Optional[ContentType] = None
    rich_content: Optional[Dict[str, Any]] = None
    extra: Dict[str, Any] = field(default_factory=dict)

    def to_payload(self) -> Dict[str, Any]:
        """JSON-safe projection used for ``$/notify``."""
        return {
            "channel": to_json(self.channel),
            "type": to_json(self.mtype),
            "title": self.title,
            "text": self.text,
            "image": self.image,
            "link": self.link,
            "userid": self.userid,
            "username": self.username,
            "ctype": to_json(self.ctype),
            "rich_content": self.rich_content,
            "extra": to_json(self.extra),
        }


@dataclass
class ServiceInfo:
    """Mirror of ``app.schemas.system.ServiceInfo`` (fields plugins read)."""

    id: str = ""
    name: str = ""
    module: str = ""
    enabled: bool = False


@dataclass
class IncomingMessage:
    """Mirror of ``app.schemas.message.IncomingMessage`` (core fields only)."""

    platform: Optional[str] = None
    userid: Optional[str] = None
    username: Optional[str] = None
    text: Optional[str] = None
    images: List[Dict[str, Any]] = field(default_factory=list)
    form: Dict[str, Any] = field(default_factory=dict)
    args: Dict[str, Any] = field(default_factory=dict)
    raw: Any = None


# Older spellings keep resolving for plugins written against them.
MessageChannel = NotificationChannel
NotificationType = MessageType
CommingMessage = IncomingMessage


def to_json(value: Any) -> Any:
    """Recursively convert enums/dataclasses to JSON-safe primitives."""
    if isinstance(value, Enum):
        return value.value
    if isinstance(value, Message):
        return value.to_payload()
    if hasattr(value, "__dataclass_fields__"):
        return {k: to_json(v) for k, v in vars(value).items()}
    if isinstance(value, dict):
        return {k: to_json(v) for k, v in value.items()}
    if isinstance(value, (list, tuple)):
        return [to_json(v) for v in value]
    return value


def __getattr__(name: str) -> Any:
    """
    Explicit failure for symbols this stdlib mirror does not carry.

    Anything not defined in this module (pydantic-backed schemas, v2-era
    engine symbols) raises :class:`PluginUnsupportedSymbol` at the plugin's
    use site instead of a bare ``AttributeError``.
    """
    if name.startswith("__") and name.endswith("__"):
        raise AttributeError(name)
    from .errors import PluginUnsupportedSymbol

    raise PluginUnsupportedSymbol(
        f"app.schemas.types.{name}",
        "the standard-library schema mirror does not carry this upstream symbol",
    )
