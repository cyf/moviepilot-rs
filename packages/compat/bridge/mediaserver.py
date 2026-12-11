"""Standard-library WebhookEventInfo adapter for optional Python plugins."""
from __future__ import annotations

import copy
import json
from dataclasses import MISSING, dataclass, field, fields
from typing import Any, Dict, Optional

from .schemas import MediaSource, to_json

__all__ = ["WebhookEventInfo"]


@dataclass(init=False)
class WebhookEventInfo:
    event: Optional[str] = None
    channel: Optional[str] = None
    server_name: Optional[str] = None
    item_type: Optional[str] = None
    item_name: Optional[str] = None
    item_id: Optional[str] = None
    item_path: Optional[str] = None
    season_id: Optional[str] = None
    episode_id: Optional[str] = None
    media_source: Optional[MediaSource] = None
    media_id: Optional[str] = None
    overview: Optional[str] = None
    percentage: Optional[float] = None
    ip: Optional[str] = None
    device_name: Optional[str] = None
    client: Optional[str] = None
    user_name: Optional[str] = None
    image_url: Optional[str] = None
    item_favorite: Optional[bool] = None
    save_reason: Optional[str] = None
    item_isvirtual: Optional[bool] = None
    media_type: Optional[str] = None
    json_object: Optional[Dict[str, Any]] = field(default_factory=dict)

    def __init__(self, **values: Any) -> None:
        values = dict(values)
        legacy = values.pop("tmdb_id", None)
        if values.get("media_source") is None and values.get("media_id") is None and legacy not in (None, ""):
            values.update(media_source=MediaSource.TMDB, media_id=str(legacy))
        for item in fields(self):
            default = item.default_factory() if item.default_factory is not MISSING else item.default
            setattr(self, item.name, values.get(item.name, default))
        if self.media_source is not None:
            self.media_source = MediaSource(self.media_source)
        if self.media_id is not None:
            self.media_id = str(self.media_id).strip()
        if bool(self.media_source) != bool(self.media_id) or self.media_id == "0":
            raise ValueError("media_source and a nonzero media_id must be supplied together")

    @property
    def tmdb_id(self) -> Optional[str]:
        return self.media_id if self.media_source == MediaSource.TMDB else None

    @tmdb_id.setter
    def tmdb_id(self, value: Any) -> None:
        if value in (None, ""):
            if self.media_source == MediaSource.TMDB:
                self.media_source = None
                self.media_id = None
        else:
            self.media_source = MediaSource.TMDB
            self.media_id = str(value)

    @classmethod
    def model_validate(cls, value: Any) -> "WebhookEventInfo":
        if isinstance(value, cls):
            return value
        if not isinstance(value, dict):
            raise ValueError("WebhookEventInfo requires an object")
        return cls(**value)

    @classmethod
    def parse_obj(cls, value: Any) -> "WebhookEventInfo":
        return cls.model_validate(value)

    def model_dump(self, *, mode: str = "python", exclude_none: bool = False, **kwargs: Any) -> Dict[str, Any]:
        exclude = kwargs.get("exclude") or set()
        include = kwargs.get("include")
        values = {item.name: getattr(self, item.name) for item in fields(self)
                  if item.name not in exclude and (include is None or item.name in include)
                  and (not exclude_none or getattr(self, item.name) is not None)}
        return to_json(values) if mode == "json" else values

    def dict(self, **kwargs: Any) -> Dict[str, Any]:
        return self.model_dump(**kwargs)

    def model_dump_json(self, **kwargs: Any) -> str:
        return json.dumps(self.model_dump(mode="json", **kwargs), ensure_ascii=False)

    def json(self, **kwargs: Any) -> str:
        return self.model_dump_json(**kwargs)

    def model_copy(self, *, update: Optional[Dict[str, Any]] = None, deep: bool = False) -> "WebhookEventInfo":
        values = self.model_dump()
        if deep:
            values = copy.deepcopy(values)
        values.update(update or {})
        return type(self)(**values)
