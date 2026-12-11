"""Legacy forms with a dynamic model and a reentrant settings save."""

from app.plugins import _PluginBase


class DynamicUi(_PluginBase):
    def init_plugin(self, config=None):
        self.config = dict(config or {})
        saved = dict(self.get_config() or {})
        saved["initialized"] = True
        if "token" not in saved:
            saved["token"] = "INIT_SECRET_02dd"
        self.update_config(saved)

    def get_state(self):
        return True

    def get_form(self):
        if self.config.get("invalid"):
            return "invalid"
        if self.config.get("oversized"):
            return [], {"name": "x" * 16385}
        return [
            {
                "component": "v-row",
                "content": [
                    {"component": "v-text-field", "props": {"model": "name", "label": "Greeting", "required": True}},
                    {"component": "v-switch", "props": {"v-model": "enabled", "label": "Enabled"}},
                    {"component": "v-switch", "props": {"v-model": "advanced", "label": "Advanced"}},
                    {
                        "component": "v-text-field",
                        "props": {
                            "model": "detail",
                            "label": "Detail",
                            "show": "enabled && advanced",
                        },
                    },
                    {"component": "v-text-field", "props": {"modelvalue": "token", "label": "Token", "type": "password", "value": "FORM_DEFAULT_SECRET_7db1", "placeholder": "FORM_DEFAULT_SECRET_7db1"}},
                    {"component": "script", "text": "<script>throw new Error('never execute')</script>"},
                ],
            }
        ], {"name": "Hello", "enabled": False, "advanced": False, "detail": "", "nested": {"tags": ["one", "two"]}, "token": "FORM_DEFAULT_SECRET_7db1"}

    def get_page(self):
        return [
            {
                "component": "v-card",
                "slots": {
                    "title": [{"component": "span", "text": "Plugin card title"}],
                    "text": [
                        {"component": "p", "text": "A local plugin page"},
                    ],
                    "actions": [
                        {
                            "component": "v-btn",
                            "text": "Save via API",
                            "props": {"color": "primary"},
                            "events": {
                                "click": {
                                    "api": "plugin/dynamic_ui/save",
                                    "method": "POST",
                                    "params": {},
                                }
                            },
                        },
                    ],
                },
            }
        ]

    def get_sidebar_nav(self):
        return [{"title": "Dynamic UI", "to": "/dynamic-ui", "section": "extensions"}]

    def get_dashboard_meta(self):
        return [
            {"key": "overview", "name": "Overview"},
            {"key": "stats", "name": "Stats"},
        ]

    def get_dashboard(self, key: str = "", **kwargs):
        title = {"overview": "Overview", "stats": "Stats", "": "Overview"}.get(key, key or "Dashboard")
        return (
            {"cols": 12, "md": 6},
            {"title": title},
            [
                {
                    "component": "v-card",
                    "slots": {
                        "title": [{"component": "span", "text": title}],
                        "text": [
                            {"component": "p", "text": f"A local plugin dashboard ({title})"},
                        ],
                    },
                }
            ],
        )

    def get_render_mode(self):
        if self.config.get("mutate_render"):
            saved = dict(self.get_config() or {})
            saved["name"] = "Changed while rendering"
            self.update_config(saved)
        return self.config.get("mode", "vuetify"), None

    def get_api(self):
        return [{"path": "/save", "endpoint": self.save, "methods": ["POST"]}]

    def save(self):
        values = dict(self.get_config() or {})
        values["name"] = "Self saved"
        self.update_config(values)
        return self.get_config()

    def stop_service(self):
        pass
