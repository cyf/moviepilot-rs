"""
Plugin data and system-config operators backed by reverse ``$/call``.

Plugin data, system-config, and plugin-instance operators use the same
method names plugins already call, translating every access into an engine
operation instead of a local database. Async variants (``async_save`` and
friends) are provided for
signature compatibility and run the synchronous reverse call on the caller's
loop (the session transport itself is thread-safe).
"""

from __future__ import annotations

from typing import Any, Dict, Optional

from .context import get_context, require_bridge
from .schemas import to_json

__all__ = ["PluginDataOper", "SystemConfigOper", "PluginInstanceOper"]


class PluginDataOper:
    """Per-plugin key/value store; operations: plugin_data_get/save/del."""

    def save(self, plugin_id: str, key: str, value: Any) -> None:
        require_bridge().call(
            "plugin_data_save",
            {"plugin_id": plugin_id, "key": key, "value": to_json(value)},
        )

    async def async_save(self, plugin_id: str, key: str, value: Any) -> None:
        self.save(plugin_id, key, value)

    def get_data(self, plugin_id: str, key: Optional[str] = None) -> Any:
        return require_bridge().call(
            "plugin_data_get",
            {"plugin_id": plugin_id, "key": key},
        )

    async def async_get_data(self, plugin_id: str, key: Optional[str] = None) -> Any:
        return self.get_data(plugin_id, key)

    def get_data_all(self, plugin_id: str) -> Any:
        return self.get_data(plugin_id, None)

    def del_data(self, plugin_id: str, key: str) -> Any:
        return require_bridge().call(
            "plugin_data_del",
            {"plugin_id": plugin_id, "key": key},
        )


class SystemConfigOper:
    """System configuration access; operations: system_config_get/set."""

    def get(self, key: Any) -> Any:
        return require_bridge().call(
            "system_config_get",
            {"key": to_json(key)},
        )

    def set(self, key: Any, value: Any) -> Any:
        return require_bridge().call(
            "system_config_set",
            {"key": to_json(key), "value": to_json(value)},
        )

    def delete(self, key: Any) -> Any:
        return require_bridge().call("system_config_delete", {"key": to_json(key)})

    def get_value(self, key: Any, keyname: str) -> Any:
        content = self.get(key)
        if isinstance(content, list):
            for item in content:
                if isinstance(item, dict) and item.get("name") == keyname:
                    return item.get("value")
        elif isinstance(content, dict):
            return content.get(keyname)
        return None

    def set_value(self, key: Any, keyname: str, value: Any) -> Any:
        content = self.get(key)
        updated = False
        if isinstance(content, list):
            for item in content:
                if isinstance(item, dict) and item.get("name") == keyname:
                    item["value"] = to_json(value)
                    updated = True
                    break
            if not updated:
                content.append({"name": keyname, "value": to_json(value)})
            return self.set(key, content)
        if isinstance(content, dict):
            content[keyname] = to_json(value)
            return self.set(key, content)
        return self.set(key, {keyname: to_json(value)})

    def delete_value(self, key: Any, keyname: str) -> Any:
        content = self.get(key)
        if isinstance(content, list):
            remaining = [
                item
                for item in content
                if not (isinstance(item, dict) and item.get("name") == keyname)
            ]
            return self.set(key, remaining)
        if isinstance(content, dict) and keyname in content:
            del content[keyname]
            return self.set(key, content)
        return None

    def get_system(self, key: str) -> Any:
        return require_bridge().call("system_config_get", {"key": key})

    def set_system(self, key: str, value: Any) -> Any:
        return require_bridge().call(
            "system_config_set", {"key": key, "value": to_json(value)}
        )


class PluginInstanceOper:
    """Plugin instance config; operations: plugin_configuration / save_plugin_configuration."""

    def get_config_data(self, instance_id: str) -> Any:
        value = require_bridge().call("plugin_configuration", {"id": instance_id})
        # The Rust command returns a revisioned public snapshot so GUI clients
        # can perform optimistic saves. Legacy plugins expect the plain config
        # mapping from ``get_config_data``; keep the revision metadata private
        # to this adapter while retaining a defensive fallback for older hosts.
        if isinstance(value, dict) and isinstance(value.get("values"), dict):
            values = dict(value["values"])
            # Declared secrets are intentionally omitted from the public
            # configuration snapshot, but the session context already carries
            # the calling plugin's own secrets for init/hooks. Preserve that
            # legacy behavior without exposing another plugin's credentials.
            context = get_context()
            if context is not None:
                secret_fields = value.get("secret_fields")
                if not isinstance(secret_fields, list):
                    secret_fields = list((value.get("secrets") or {}).keys())
                for key in secret_fields:
                    if key in context.configuration:
                        values[key] = context.configuration[key]
            return values
        return value

    def save_config_data(
        self,
        instance_id: str,
        source_plugin_id: str,
        config_data: Dict[str, Any],
        configuration_schema: Any = None,
    ) -> Any:
        current = require_bridge().call("plugin_configuration", {"id": instance_id})
        values: Dict[str, Any] = dict(config_data)
        payload: Dict[str, Any] = {
            "plugin_id": source_plugin_id,
            "instance_id": instance_id,
            "values": values,
            "secrets": {},
        }
        if configuration_schema is not None:
            payload["configuration_schema"] = configuration_schema
        if isinstance(current, dict):
            saved_values = current.get("values")
            if isinstance(saved_values, dict):
                merged = dict(saved_values)
                merged.update(values)
                payload["values"] = merged
            # Revision fields are mandatory on the native command boundary.
            # A legacy host that does not return them still receives the old
            # shape and can provide its own compatibility behavior.
            for key in ("installation_revision", "revision"):
                if key in current:
                    payload[key] = current[key]
        result = require_bridge().call(
            "save_plugin_configuration",
            {
                "configuration": to_json(payload),
            },
        )
        # A self-save runs inside an active hook. The host persists it without
        # replacing that hook's process; keep the local context aligned with the
        # acknowledged configuration for subsequent get_config/init calls.
        context = get_context()
        if context is not None:
            configuration = dict(payload["values"])
            if isinstance(result, dict):
                public = result.get("values")
                if isinstance(public, dict):
                    configuration = dict(public)
                present = result.get("secrets") or {}
                for key, exists in present.items():
                    if exists:
                        if key in payload["values"]:
                            configuration[key] = payload["values"][key]
                        elif key in context.configuration:
                            configuration[key] = context.configuration[key]
            context.configuration = configuration
        return result
