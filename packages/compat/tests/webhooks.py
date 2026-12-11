"""Optional bridge model and dispatch contracts; no third-party dependencies."""
import io
import json
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from bridge import imports
from bridge.events import Event, EventManager
from bridge.host import PluginSession, Transport
from bridge.mediaserver import WebhookEventInfo
from bridge.schemas import EVENT_SUBSCRIPTION_ALIASES, MediaSource


class WebhookModelTests(unittest.TestCase):
    def test_import_aliases_and_legacy_identity_round_trip(self):
        imports.install_legacy_import_hook()
        from app.schemas import WebhookEventInfo as RootModel
        from app.schemas.mediaserver import WebhookEventInfo as ModuleModel
        self.assertIs(RootModel, ModuleModel)
        value = ModuleModel(tmdb_id=123, event="ItemDeleted", json_object={"Path": "电影"})
        self.assertEqual(value.media_source, MediaSource.TMDB)
        self.assertEqual(value.tmdb_id, "123")
        self.assertNotIn("tmdb_id", value.model_dump())
        self.assertEqual(value.model_dump(mode="json")["media_source"], "themoviedb")
        self.assertEqual(EVENT_SUBSCRIPTION_ALIASES["media_server_webhook"], "webhook.message")

    def test_identity_precedence_validation_and_setter(self):
        value = WebhookEventInfo(tmdb_id=123, media_source="imdb", media_id=" tt123 ")
        self.assertIsNone(value.tmdb_id)
        self.assertEqual(value.media_id, "tt123")
        for fields in ({"media_source": "themoviedb"}, {"media_id": "123"}, {"tmdb_id": 0}):
            with self.assertRaises(ValueError):
                WebhookEventInfo(**fields)
        value.tmdb_id = 321
        self.assertEqual(value.media_source, MediaSource.TMDB)
        self.assertEqual(value.tmdb_id, "321")
        value.tmdb_id = None
        self.assertIsNone(value.media_source)
        self.assertIsNone(value.media_id)

    def test_typed_event_and_acknowledged_handler_failures(self):
        manager = EventManager()
        seen = []
        @manager.register("webhook.message")
        def handler(event):
            seen.append(event.event_data.event)
            raise RuntimeError("expected fixture failure")
        @manager.register("webhook.message")
        def second_handler(event):
            seen.append("second handler")
        with self.assertRaises(RuntimeError):
            manager.dispatch(Event("webhook.message", WebhookEventInfo(event="ItemDeleted")), raise_errors=True)
        self.assertEqual(seen, ["ItemDeleted", "second handler"])


class AcknowledgedEventTests(unittest.TestCase):
    def test_missing_kind_returns_rpc_error_instead_of_success(self):
        for parameters in ({}, {"event": {}}, {"event": ""}, {"subscription": ""}):
            with self.subTest(parameters=parameters):
                output = io.StringIO()
                session = PluginSession(Transport(stdout=output))
                session._plugin = object()
                session._safe_dispatch(42, "plugin.event", {"params": parameters})
                response = json.loads(output.getvalue())
                self.assertEqual(response["id"], 42)
                self.assertNotIn("result", response)
                self.assertIn("event kind or subscription", response["error"]["message"])

    def test_legacy_notification_without_kind_is_logged_without_reply(self):
        output = io.StringIO()
        session = PluginSession(Transport(stdout=output))
        with self.assertLogs("moviepilot.plugin.host", level="ERROR") as logs:
            session._handle_event({})
        self.assertIn("without a subscription/kind", logs.output[0])
        self.assertEqual(output.getvalue(), "")


if __name__ == "__main__":
    unittest.main()
