# MoviePilot

[简体中文](README.zh-Hans.md)

MoviePilot is a self-hosted media automation app for movies, TV shows, and music. It helps you discover titles, manage subscriptions, search indexers and sites, send downloads to your torrent client, and organize completed files into your library. You can also automate tasks with scheduled workflows and extend it with plugins.

The desktop app runs on Windows, macOS, and Linux. Each profile runs a single background daemon (`mpd`) that keeps automation running even after you close the desktop window, and serves the desktop app (`mpg`), CLI (`mpc`), REST API, and MCP clients.

## Installation

### Desktop & standalone packages

Prebuilt packages are available on [GitHub Releases](https://github.com/cyf/moviepilot-rs/releases):

- **`full`**: Desktop app + background daemon + CLI (best for running locally).
- **`client`**: Desktop app only (for connecting to a remote daemon).
- **`headless`**: Daemon + CLI only (for servers without a GUI; Linux builds include both glibc and musl).

All three editions are available as ZIP archives. Windows and macOS also offer installers, and Linux offers DEB/RPM (glibc) as well as APK for Alpine and IPK for OpenWrt (musl `headless`).

- **System-wide installers (`full` / `headless`)** register and start a system service automatically (`systemd`, `OpenRC`, `procd`, `launchd`, or Windows Service). The service profile lives at `%ProgramData%/MoviePilot` (Windows), `/Library/Application Support/MoviePilot` (macOS), or `/var/lib/moviepilot` (Linux). Add your user to the `MoviePilot` (Windows), `_moviepilot` (macOS), or `moviepilot` (Linux) group for local admin access, then run `mpc init` to create your first remote login account.
- **Standalone ZIP archives** can be started manually with `mpd --profile /path/to/profile` (and pass `--profile` to `mpc` as well). If omitted, it defaults to your current user profile.
- **Python plugins**: Install Python 3.10+ and set the interpreter path in Settings if you want to run Python plugins.

### Docker

Multi-arch images (`linux/amd64`, `linux/arm64`) are published to `ghcr.io/cyf/moviepilot-rs`:

| Tag                | Description                     |
| ------------------ | ------------------------------- |
| `latest`, `stable` | Latest stable release           |
| `beta`             | Latest beta release             |
| `nightly`          | Latest tested build from `main` |
| `vX.Y.Z`           | Specific release                |
| `sha-abcdef0`      | Specific commit                 |

Quick start with `docker run`:

```sh
docker run -d \
  --name moviepilot \
  -p 127.0.0.1:3032:3032 \
  -v moviepilot:/data \
  ghcr.io/cyf/moviepilot-rs:nightly

docker exec -it moviepilot mpc init
```

Or with Docker Compose (using the included `docker-compose.yml` and `.env.example`):

1. Copy `.env.example` to `.env` and adjust `VERSION` or `PORT` if needed.
2. Start the container and create your first admin account:

   ```sh
   docker compose up -d
   docker compose exec moviepilot mpc init
   ```

Notes for Docker:

- Persistent data is stored in `/data`. If you use a bind mount, make sure UID `1000` has write permissions.
- Mount your download and media library folders into the container so MoviePilot can see and organize completed files. If your downloader runs elsewhere, configure path mappings in Settings.
- Python 3 is preinstalled at `/usr/bin/python3` for Python plugins.
- For offline maintenance (`mpd vault` or `mpd recovery`), stop the container first and run the command in a temporary container with the same volume.

## Remote access & API

In Docker, once you create an admin account, the daemon listens on `0.0.0.0:3032` by default (Compose binds `127.0.0.1:3032` on the host). On non-Docker installs, enable the listener under **Settings → Remote API and MCP**.

REST (`/api/v1/...`), Streamable HTTP MCP (`/mcp`), and media server callbacks (`/callback/...`) share the same port:

- **Desktop remote login**: Sign in with your MoviePilot username and password.
- **API & HTTP MCP**: Use separate, revocable bearer tokens scoped to your account role (manage them in Settings or via `mpc accounts --input -`). See the [OpenAPI specification](packages/core/assets/openapi.yaml).
- **Local stdio MCP**: Point your MCP client to `mpd mcp`.
- **Media server callbacks**: Enable callbacks separately, set a callback token, and send it in the `X-API-Key` header.
- **Reverse proxies**: In Docker, `trusted_proxies` defaults to the Docker gateway and loopback (`127.0.0.0/8`, `::1/128`). Set `trusted_proxies` in `.env` to a comma-separated list of proxy IPs/CIDRs (or leave empty to disable `X-Forwarded-For` handling). Non-Docker installs trust no proxies by default.

Verify the listener is reachable (an unauthenticated request should return HTTP `401`):

```sh
curl -i --max-time 5 http://127.0.0.1:3032/api/v1/status
```

## Credential Vault & backups

Saved credentials (API keys, passwords, cookies, bot tokens) are encrypted using a 32-byte master key. System services and Docker generate a `vault-key` file in the profile directory on first startup:

- **Windows**: `%ProgramData%/MoviePilot/vault-key`
- **macOS**: `/Library/Application Support/MoviePilot/vault-key`
- **Linux**: `/var/lib/moviepilot/vault-key`
- **Docker**: `/data/vault-key`

You can also supply the master key externally (which takes precedence over the profile key file):

- **`MOVIEPILOT_VAULT_KEY_FILE`**: Path to a file containing 32 raw bytes or 64 hex characters (use `0400`/`0600` permissions on Unix).
- **`MOVIEPILOT_VAULT_KEY`**: 64-character hex key via environment variable.
- **Docker Secret**: Mount at `/run/secrets/moviepilot-vault-key`.
- **systemd**: Use `LoadCredentialEncrypted=moviepilot-vault-key:/path/to/encrypted-credential`.

Keep your `vault-key` backed up separately from your data directory. If you run a standalone ZIP deployment, initialize the Vault before starting `mpd`:

```sh
mpd --profile /path/to/profile vault init
```

Common maintenance commands (run while `mpd` is stopped):

```sh
# Back up, rotate, or restore the Vault
mpd --profile /path/to/profile vault backup /path/to/vault.backup
mpd --profile /path/to/profile vault rotate --new-key-file /secure/path/next-key
mpd --profile /path/to/profile vault restore /path/to/vault.backup --backup-key-file /secure/path/backup-key

# Inspect or restore database snapshots
mpd --profile /path/to/profile recovery --help
```

## Building from source

Prerequisites:

- Latest Node.js LTS & `pnpm`
- Rust toolchain pinned in `rust-toolchain.toml`
- Windows: MSVC C++ build tools | macOS: Xcode Command Line Tools | Linux: system packages listed in [ci.yml](.github/workflows/ci.yml)

```sh
pnpm install --frozen-lockfile
pnpm desktop
```

### Repository layout & commands

- `packages/core`: Automation engine, storage, provider adapters, and HTTP/MCP server
- `packages/runtime`: Daemon lifecycle, IPC, and OS service integration
- `apps/cli`: `mpc` CLI, `mpd` daemon, and `mp-install` service helper
- `apps/desktop`: Tauri 3 + React + Fluent UI v9 desktop client (`mpg`)
- `packages/sdk`: Rust plugin SDK (`moviepilot-sdk`)
- `packages/compat`: Python 3.10+ plugin compatibility bridge ([README](packages/compat/README.md))

| Task                          | Command                                                               |
| ----------------------------- | --------------------------------------------------------------------- |
| Run frontend in browser (dev) | `pnpm dev`                                                            |
| Run full desktop app (dev)    | `pnpm desktop`                                                        |
| Build CLI & daemon            | `pnpm cli:build`                                                      |
| List CLI operations           | `mpc operations`                                                      |
| Run Rust tests                | `cargo test --workspace --exclude moviepilot-desktop`                 |
| Run UI tests (Playwright)     | `pnpm test:ui`                                                        |
| Run Windows native smoke test | `pnpm test:desktop`                                                   |
| Format, lint & typecheck      | `pnpm format`, `pnpm lint`, `pnpm typecheck`                          |
| Regenerate TS/JSON bindings   | `pnpm bindings`                                                       |
| Package editions              | `pnpm package:headless` / `pnpm package:client` / `pnpm package:full` |

## License

This project is based on the original [MoviePilot](https://github.com/jxxghp/MoviePilot) and follows the same open-source license: **GNU General Public License v3.0** ([LICENSE.md](LICENSE.md)).
