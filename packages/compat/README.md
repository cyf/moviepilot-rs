# Python SDK compatibility (`packages/compat`)

A **standard-library-only Python 3.10+** shim that hosts **unmodified MoviePilot
v2/v3 plugins** as persistent session processes speaking the engine's native
plugin session protocol (newline-delimited JSON-RPC 2.0 over stdio). The
session protocol (`session_protocol: 1`) is defined by
`docs/architecture/plugin-session-protocol.md`, implemented by the Rust SDK in
`packages/sdk` (the `moviepilot-sdk` crate) and hosted by
`packages/core/src/plugins/`; this package is the Python side of that bridge.

Nothing here imports third-party packages. Only what the engine session can
actually answer for is exposed; every other unsupported symbol fails loudly with
`PluginUnsupportedSymbol` instead of returning a silent stub.

## Layout

```
packages/compat/
├── bridge/
│   ├── host.py          # session process: $/initialize handshake, plugin.* dispatch,
│   │                    # $/event push, $/cancel, $/shutdown, reverse $/call / $/notify
│   ├── base.py   # _PluginBase (attributes, hooks, and data/config access)
│   ├── imports.py       # meta_path finder: legacy app.* -> shim (curated alias/symbol tables)
│   ├── events.py        # EventManager with @eventmanager.register, sync + async dispatch
│   ├── chain.py         # PluginChain facade -> engine operations over $/call
│   ├── config.py        # settings shim (PLUGIN_DATA_PATH etc.) from the session context
│   ├── schemas.py       # stdlib mirror of app.schemas.types (+ Message, event alias map)
│   ├── mediaserver.py   # stdlib WebhookEventInfo model adapter for normalized media-server callbacks
│   ├── data.py      # PluginDataOper / SystemConfigOper / PluginInstanceOper over $/call
│   ├── log.py           # app.log shim -> stderr (the host captures it)
│   ├── context.py       # session context + host bridge registry + cancellation probe
│   └── errors.py        # PluginError / PluginUnsupportedSymbol / PluginHostError / ...
└── tests/
    ├── fixtures/
    │   ├── cloud_notify/   # v2-style notification plugin (form/command/service/api/events) + manifest.json
    │   └── data_tracker/   # stateful plugin (get_data/save_data + chain call + slow page) + manifest.json
    └── acceptance.py         # stdlib driver: spawns host.py as the engine host does, full round trip
```

## Running

The engine host (`packages/core/src/plugins/session.rs`, command built by
`plugin_command` in `packages/core/src/plugins/mod.rs`) launches a Python
session with:

```
python -I -B -u <this package>/bridge/host.py
```

The daemon locates the bridge independently of the GUI. Development builds
use the sibling `packages/compat` directory. Installed builds look beside the
executable, in its `resources/compat` directory, in macOS
`Contents/Resources/compat`, or in the Linux package/AppImage resource
directory. A separately distributed CLI must include the compatibility
resources to run Python plugins. `MOVIEPILOT_PYTHON_SHIM` can explicitly select
a package directory; it must contain `bridge/host.py`, and an invalid override
fails instead of selecting a different package silently. Release builds do
not fall back to the build machine's source directory.

The host supplies these environment values:

| Variable                      | Meaning                                         |
| ----------------------------- | ----------------------------------------------- |
| `MOVIEPILOT_SESSION_PROTOCOL` | `1`                                             |
| `MOVIEPILOT_PLUGIN_ID`        | installation ID                                 |
| `MOVIEPILOT_PLUGIN_INSTANCE`  | instance/clone ID                               |
| `MOVIEPILOT_PLUGIN_DATA_DIR`  | private data directory                          |
| `MOVIEPILOT_PLUGIN_ROOT`      | directory containing the plugin's `__init__.py` |
| `MOVIEPILOT_PYTHON_ENTRY`     | entry file (e.g. `__init__.py`)                 |
| `MOVIEPILOT_PYTHON_CLASS`     | plugin class name (e.g. `CloudNotify`)          |

Because `-I` strips script/environment `sys.path`, `host.py` inserts its own
package parent into `sys.path` before importing `bridge` siblings,
and reconfigures stdio to UTF-8 (Windows defaults otherwise).

Self-check from the repository root:

```
python -I packages/compat/tests/acceptance.py
```

It performs the handshake against both fixtures, exercises every implemented
method, a reverse `$/call` (`plugin_data_get/save`, `search_resources`), a
`$/notify`, a pushed `$/event` (sync handler, async handler, and a handler
that itself posts a notification), `$/cancel` of an in-flight slow call, the
`PluginUnsupportedSymbol` error path, `$/describe`, and `$/shutdown` with a
clean exit code.

## Protocol methods implemented (host → plugin)

| Method                  | Upstream call                     | Notes                                                                                                                                                                        |
| ----------------------- | --------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `$/initialize`          | handshake                         | binds session context, installs legacy import finder, imports the plugin package (`MOVIEPILOT_PYTHON_*` / session params), constructs the class, answers with the descriptor |
| `plugin.init`           | `init_plugin(config)`             | params accepted as `{"config": {...}}` or a bare config object                                                                                                               |
| `plugin.state`          | `get_state()`                     |                                                                                                                                                                              |
| `plugin.form`           | `get_form()`                      | returns `[elements, model]`                                                                                                                                                  |
| `plugin.page`           | `get_page()`                      |                                                                                                                                                                              |
| `plugin.routes`         | `get_api()`                       | endpoint callables are encoded as dotted handles (e.g. `CloudNotify.status`)                                                                                                 |
| `plugin.commands`       | `get_command()`                   | `EventType` members serialize to their string values                                                                                                                         |
| `plugin.services`       | `get_service()`                   | `func` callables encoded as dotted handles                                                                                                                                   |
| `plugin.module`         | `get_module()`                    | module declaration data is JSON-encoded                                                                                                                                      |
| `plugin.actions`        | `get_actions()`                   | workflow action declarations are JSON-encoded                                                                                                                                |
| `plugin.dashboard`      | `get_dashboard(key, **kwargs)`    | accepts `{key, kwargs}` and returns dashboard data                                                                                                                           |
| `plugin.dashboard_meta` | `get_dashboard_meta()`            | dashboard metadata is JSON-encoded                                                                                                                                           |
| `plugin.render_mode`    | `get_render_mode()`               | returns the `(mode, stylesheet)` pair                                                                                                                                        |
| `plugin.sidebar_nav`    | `get_sidebar_nav()`               | sidebar navigation declarations are JSON-encoded                                                                                                                             |
| `plugin.event`          | `@eventmanager.register` handlers | acknowledged durable event call; handler failures are returned to the engine for review                                                                                      |
| `$/describe`            | —                                 | descriptor + per-method JSON Schemas                                                                                                                                         |
| `$/shutdown`            | `stop_service()` then `close()`   | answered, then the process exits 0                                                                                                                                           |
| `$/cancel`              | —                                 | marks the in-flight `plugin.*` call; the late result is discarded and `-32001` is answered. Long hooks can poll `_PluginBase.is_call_cancelled()` cooperatively              |
| `$/event`               | `@eventmanager.register` handlers | notification push; see subscription map below                                                                                                                                |

Reverse calls (plugin → host): `$/call {operation, arguments}`,
`$/notify {title, text, channel, data}`, `$/publish {event, data}`.

Descriptor shape: `{"session_protocol": 1, "plugin": {id, name,
version}, "methods": [...], "events": [...], "contributions": {form, page,
commands, services, routes, module, actions, dashboard, dashboard_meta,
render_mode, sidebar_nav}}`. `methods` and
`contributions` are derived from hooks the plugin class actually overrides
(`plugin.init` is always served; the other
`plugin.*` methods are advertised only when the plugin overrides the
corresponding hook). `events` carries the
host subscription names the plugin registered handlers for.

Push events are dispatched on the session thread after mapping host
subscription kinds onto `EventType` values
(`bridge.schemas.EVENT_SUBSCRIPTION_ALIASES`):

| Host kind                | Upstream EventType                         |
| ------------------------ | ------------------------------------------ |
| `download_completed`     | `DownloadAdded` (`download.added`)         |
| `files_organized`        | `TransferComplete` (`transfer.complete`)   |
| `subscription_completed` | `SubscribeComplete` (`subscribe.complete`) |
| `site_refreshed`         | `SiteRefreshed` (`site.refreshed`)         |
| `media_server_webhook`   | `WebhookMessage` (`webhook.message`)       |

Durable engine delivery requires a static manifest capability and binding:

```json
{
  "capabilities": ["plugin.event"],
  "events": [{ "event": "media_server_webhook", "method": "plugin.event" }]
}
```

Handler decorators advertise subscriptions in the session descriptor; the engine
does not automatically synchronize them into manifest bindings. `plugin.event`
acknowledges handler completion and propagates handler failures into the engine's
delivery review. Legacy `$/event` notification pushes remain unacknowledged.

For media-server callbacks, `Event.event_data` is a `WebhookEventInfo` adapter
importable from `app.schemas.mediaserver` and `app.schemas`. It preserves
attribute access, paired nonzero `media_source`/`media_id`, the legacy `tmdb_id`
property and common model validation/dump/JSON/copy methods using only the
standard library. This is a bounded compatibility surface, not every Pydantic
method. See [listener setup, callback fields and limitations](../../docs/guides/media-server-callbacks.md).

For other events, `Event.event_data` carries the host `data` payload plus
`__subscription__`, `__sequence__` and the raw `__event__` object when supplied.
Unknown kinds dispatch by their raw string.

## Serialization rules (documented, not silent)

Host-bound values are JSON-safe by construction:

- `Enum` members (including `MediaType.TV`) → their **value** (`"电视剧"`).
- Callables (service `func`, API `endpoint`) → dotted handle strings
  (`"CloudNotify.sync"`); the engine cannot invoke Python callables across the
  wire, only reference them.
- `dataclasses` → field dicts; `set`/`frozenset` → lists; `Path`/`bytes` →
  strings; `datetime` and unknown objects → **error**, never `[object]`.
- Plugin hooks returning coroutine objects are awaited on a private loop.

Anything the shim cannot serialize fails the call with a JSON-RPC error; it
is never coerced quietly.

## `_PluginBase` surface (base.py)

Attributes: `plugin_name`, `plugin_desc`, `plugin_icon`, `plugin_version`,
`plugin_label`, `plugin_author`, `plugin_author_url`,
`plugin_config_prefix`, `plugin_order`, `auth_level`, `is_clone`.

Hooks (overridable): `init_plugin`, `get_state`, `get_form`, `get_page`,
`get_api`, `get_command`, `get_service`, `get_module`, `get_actions`,
`get_dashboard`, `get_dashboard_meta`, `get_render_mode`,
`get_sidebar_nav`, `stop_service`, `close`, plus `get_name` and
`is_call_cancelled`.

Instance members: `chain` (see below), `eventmanager`, `plugindata`,
`systemconfig`, `systemmessage` (message posting over `$/notify`).

Service accessors (reverse-call backed):

| Method          | Engine operation                                                                           |
| --------------- | ------------------------------------------------------------------------------------------ |
| `get_config`    | `plugin_configuration` (plain public values mapping)                                       |
| `update_config` | `save_plugin_configuration` (adapter supplies current revisions)                           |
| `get_data`      | `plugin_data_get` (session-scoped reverse call)                                            |
| `save_data`     | `plugin_data_save` (session-scoped reverse call)                                           |
| `del_data`      | `plugin_data_del` (session-scoped reverse call)                                            |
| `systemconfig`  | `system_config_get/set/delete` (explicit manifest permission; bounded compatibility store) |
| `post_message`  | `$/notify`                                                                                 |
| `get_data_path` | local `MOVIEPILOT_PLUGIN_DATA_DIR/<Class>` (no round trip)                                 |

`get_database`, `get_agent_pets`, `get_media_source`, `get_auth_providers`,
`get_agent_tools`, `get_database_models`, `get_database_migrations` raise
`PluginUnsupportedSymbol` (no engine equivalent yet in the session bridge).

## `chain` facade (chain.py)

The authoritative list is `SUPPORTED_CHAIN_OPERATIONS` in `chain.py`:

| Chain method                         | Engine operation                     |
| ------------------------------------ | ------------------------------------ |
| `recognize(name)`                    | `recognize`                          |
| `search_medias(query)`               | `search`                             |
| `search_torrents(query)`             | `search_resources`                   |
| `search_people`                      | `search_people`                      |
| `search_collections`                 | `search_collections`                 |
| `download(...)` / `submit`           | `submit`                             |
| `submit_on`                          | `submit_on`                          |
| `list_torrents` / `downloads`        | `downloads`                          |
| `download_history`                   | `download_history`                   |
| `control_download(hash, action)`     | `control_download`                   |
| `subscriptions`                      | `subscriptions`                      |
| `add_subscribe` / `update_subscribe` | `save_subscription`                  |
| `delete_subscribe`                   | `delete_subscription`                |
| `subscription_history`               | `subscription_history`               |
| `library`                            | `library`                            |
| `library_inventory`                  | `library_inventory`                  |
| `refresh_library`                    | `refresh_library`                    |
| `media_server_libraries`             | `media_server_libraries`             |
| `sync_server_library`                | `sync_server_library`                |
| `preview_organization`               | `preview_organization`               |
| `execute_organization`               | `execute_organization`               |
| `run_subscriptions`                  | `run_subscriptions`                  |
| `run_rss`                            | `run_rss`                            |
| `post_message(message)`              | `$/notify` (not a catalog operation) |

Any other chain attribute (`transfer_path`, `invoke_module`, cookie/site/
torrent helpers, …) raises `PluginUnsupportedSymbol` listing exactly what is
supported.

## Legacy import coverage (imports.py)

Restricted to what this shim can back.

**Fully backed (alias to shim module):** `app.plugins`,
`app.plugins._PluginBase`, `app.sdk.plugin`, `app.sdk.plugin.base`,
`app.core.event`, `app.runtime.events`, `app.sdk.events`,
`app.core.config`, `app.core.config.settings`, `app.runtime.config`,
`app.sdk.config`, `app.log`, `app.sdk.logging`, `app.runtime.log`,
`app.schemas`, `app.schemas.types`, `app.schemas.message`,
`app.db.oper.plugindata`, `app.db.plugindata_oper`,
`app.db.oper.systemconfig`, `app.db.systemconfig_oper`,
`app.db.oper.plugininstance`, `app.chain`, `app.chain.base`.

`app.schemas.mediaserver` exposes the supported `WebhookEventInfo` adapter;
other media-server schemas are not implied by that alias.

**Symbol-level renames honored** (`SYMBOL_ALIASES`):
`MessageChannel` → `NotificationChannel`, `NotificationType` → `MessageType`,
and the `PluginChian` typo alias; `app.plugins` package-root symbols
`_PluginBase` / `PluginChain` resolve lazily from the shim.

**`app.schemas.types` symbols provided** (`schemas.py`, enum names and
values): `MediaType`,
`MediaSource`, `ReplyMode`, `SortType`, `TorrentStatus`,
`TorrentQueryStatus`, `DownloadTaskState`, `EventType`, `ChainEventType`,
`SystemConfigKey`, `ProgressKey`, `MediaImageType`, `MessageType`,
`ContentType`, `NotificationChannel`, `DownloaderType`, `MediaServerType`,
`MediaRecognizeType`, `UserConfigKey`, `StorageSchema`, `ModuleType`,
`OtherModulesType`, `NameValueEnum`, `ScrapingPolicy`, `ScrapingTarget`,
`ScrapingMetadata`, plus `Message` / `IncomingMessage` / `ServiceInfo` from
`app.schemas.message` / `app.schemas.system` and the compatibility aliases
`MessageChannel` / `NotificationType` / `CommingMessage`. Upstream symbols
that sit on pydantic models (the TMDB/Douban schemas, `MediaConf`,
`TmdbPerson`, …) or on engine services are **not** mirrored: accessing any
name that is not in `__all__` raises `PluginUnsupportedSymbol` through the
module-level `__getattr__`, so the failure is explicit at the plugin's use
site.

**Registered but unsupported (import raises `PluginUnsupportedSymbol`):** the
`app.helper.*` (sites, rule,
message, progress, redis, torrent, transferhistory, wallpaper, audio, agent,
cookie, …), `app.utils.*` (system, string, common, http, singleton, …),
`app.db.*` beyond the three operator modules, `app.core.*` beyond
`config`/`event`/`context`→(unsupported)/`metainfo`, `app.chain.*` beyond
`base`, `app.modules.*`, `app.agent.*`, `app.domain.*`.

**Unregistered `app.*` paths** are blocked with the same
`PluginUnsupportedSymbol`;
virtual parent packages (`app`, `app.core`, `app.helper`, `app.utils`, …)
synthesize so a stray filesystem `app` package can never shadow the shim.

## Honest gaps

- `plugin_data_get` / `plugin_data_save` / `plugin_data_del` and
  `system_config_get/set/delete` are session-only reverse operations rather
  than public command-catalog entries. Plugin data is automatically scoped to
  the authenticated installation. System configuration requires explicit
  manifest permission and is stored in a separate installation-scoped bounded
  compatibility collection; it does not expose stored settings, credentials or
  other plugins' private data.
- The five documented durable v1 kinds map cleanly, but plugins that register
  handlers for **other** EventTypes (e.g. `UserMessage`, `PluginAction`)
  receive nothing: the engine outbox only publishes
  `download_completed`/`files_organized`/`subscription_completed`/
  `site_refreshed`/`media_server_webhook` today. Decorators alone do not add
  an engine subscription; each durable binding must also be in the manifest.
- Remote commands and routes are still advertised data; chat command routing
  and HTTP endpoint mounting remain future work. Interval entries from
  `get_service` are scheduled by the daemon: `kwargs.seconds` is bounded to
  5 seconds through one year while `get_state()` is active, the next run is
  persisted in `plugin_service_schedules`, and the returned callable is invoked through a
  constrained `plugin.call` handle. A failed call records its code and waits
  for the next interval instead of replaying an uncertain effect. Optional
  function arguments use `args` and `call_kwargs` in the service descriptor.
- `get_dashboard`, `get_module`, `get_actions`, `get_dashboard_meta`,
  `get_render_mode` and `get_sidebar_nav` contributions round-trip through
  explicit host methods. The desktop still does not execute those declarations
  as Vue/module-federation UI or workflow registrations.
- `$/cancel` is cooperative: a hook that ignores `is_call_cancelled()` keeps
  running to completion (the result is still discarded and `-32001` answered,
  and the host kills after its grace window). CPython cannot preempt a thread.
- `plugin.init` is invoked by the host as `plugin.init`; the handshake itself
  does not call it, matching `init_plugin(config)` semantics where config
  arrives at activation time.
- Python plugins requiring pydantic models, `app.modules` database access,
  or the full `chain` surface (cookie parsing, torrent helpers, site APIs,
  etc.) will hit `PluginUnsupportedSymbol`.

## License

See the repository [LICENSE.md](../../LICENSE.md).
