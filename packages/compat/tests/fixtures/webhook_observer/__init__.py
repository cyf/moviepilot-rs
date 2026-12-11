from app.core.event import eventmanager
from app.plugins import _PluginBase
from app.schemas.mediaserver import WebhookEventInfo
from app.schemas.types import EventType, MediaSource


class WebhookObserver(_PluginBase):
    plugin_name = "Webhook observer fixture"
    plugin_version = "1.0.0"

    def init_plugin(self, config=None):
        pass

    def get_state(self):
        return True

    def get_form(self):
        return [], {}

    def get_page(self):
        return []

    def get_api(self):
        return []

    def stop_service(self):
        pass

    @eventmanager.register(EventType.WebhookMessage)
    def webhook(self, event):
        info = event.event_data
        assert isinstance(info, WebhookEventInfo)
        if info.json_object.get("Fail"):
            raise RuntimeError("fixture handler failure")
        assert info.media_source == MediaSource.TMDB
        assert info.tmdb_id == "123"
        self.save_data("seen", info.model_dump(mode="json"))
