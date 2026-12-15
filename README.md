# MoviePilot

[简体中文](README.zh-Hans.md)

MoviePilot is a local application for movies, TV, and music. It discovers titles, keeps subscriptions, searches releases, sends downloads, and organizes finished files into a library. One profile has one background daemon. The desktop app, the `mpc` command, and optional remote API or MCP clients all talk to that daemon.

Closing the window leaves MoviePilot in the tray. **Quit desktop** closes the window and leaves automation running. **Stop daemon and quit** stops both. `mpc daemon stop` stops the daemon from the terminal.

## Run

Install Node.js 26, pnpm, and a stable Rust toolchain. The desktop host uses Chromium Embedded Framework (CEF), so no system WebView is required. Windows needs the MSVC C++ build tools. macOS needs Xcode Command Line Tools. Linux needs GTK 4, AppIndicator, librsvg, OpenSSL, D-Bus, and CEF runtime libraries; `.github/workflows/ci.yml` lists the tested apt packages. The desktop client uses the OS keyring for its remote access token. Provision an external master key for the daemon Vault before saving credentials.

```sh
pnpm install
pnpm desktop
```

`pnpm dev` opens a browser preview of the interface. Connect services and run automation from `pnpm desktop`. The desktop starts the daemon when it needs one.

In Settings, add the services you use and save them before testing the connection. Metadata can come from TMDB, Bangumi, AniList, Douban, TheTVDB, or IMDb. Downloads go to qBittorrent, Transmission, or rTorrent. Set an absolute library directory. If the downloader is on another machine, mount its download folder locally and map the remote path to that folder.

Finished files are hardlinked when possible and copied when the source and library are on different drives. The download is left in place for seeding. A name that would overwrite an existing file is refused until you choose what to do.

## Docker

The container runs the daemon and `mpc`; it does not include the desktop app. Pushes to the default branch and version tags publish an image to `ghcr.io/<owner>/<repository>`. GHCR packages start private; change the package visibility if the pulling host cannot authenticate.

```sh
docker run -d --name moviepilot \
  -p 33261:33261 \
  -v moviepilot:/data \
  -e TZ=UTC \
  ghcr.io/<owner>/<repository>:latest
```

The profile lives in `/data`. A named volume inherits the image's `1000:1000` ownership; for a bind mount, make it writable by UID 1000. Mount download and library directories at stable paths inside the container and configure those container paths in Settings. For credential-backed integrations, mount the Vault master key as a Docker Secret.

Run `mpc` inside the running container:

```sh
docker exec moviepilot mpc --profile /data/profile daemon status
docker exec moviepilot mpc --profile /data/profile operations
```

The API and MCP listener is disabled by default. Enable it with `mpc describe rotate_mcp_token` and `mpc describe save_mcp_config`, and set its bind address to `0.0.0.0` before publishing port 33261. The daemon writes logs under `/data/profile/logs/`, so `docker logs` only shows startup failures.

To build the image locally:

```sh
docker build -t moviepilot .
```

## Desktop connection

Choose **Local** or **Remote** when MoviePilot Desktop opens. Local connects to the daemon on this computer. Remote uses the server URL and its API and MCP access token. Use **Switch server** at the bottom of the sidebar to change servers.

## Command line

`mpc` uses the same profile and daemon as the desktop.

```sh
cargo install --path apps/cli --locked
mpc operations
mpc describe subscriptions
mpc call dashboard
mpc daemon status
```

`mpc daemon start` starts the daemon or attaches to the one already running. `mpc daemon status` only reports status. Pass `--profile` to use a directory other than the default application-data profile.

`pnpm cli:build` writes `mpc` and `mpd` to `target/release/`. `mpd` is the daemon. `mpd mcp` exposes selected operations to a local MCP client. A saved remote API and MCP listener starts with the daemon and stays off until you enable it.

`mpd service install` registers an optional boot service for a machine profile. Normal use does not install one.

## Vault

Initialize the Vault before saving integration credentials. Supply a random 32-byte master key through one of these sources:

- Set `MOVIEPILOT_VAULT_KEY_FILE` to a protected file outside the profile. The file can contain 32 raw bytes or 64 hexadecimal characters. On Unix, use mode `0400` or `0600`. On Windows, grant file access only to the account running the daemon and the administrators responsible for recovery.
- Mount a Docker Secret at `/run/secrets/moviepilot-vault-key` with owner-only access and the daemon's UID. With Docker Compose file-backed secrets, set access on the source file.
- Use systemd `LoadCredentialEncrypted=moviepilot-vault-key:/path/to/encrypted-credential` to supply the key to the daemon at runtime.
- Use `MOVIEPILOT_VAULT_KEY` for a hexadecimal key injected into the process environment by a secret manager.

Keep the daemon stopped while running these commands. Supply the same master key to the offline commands and the daemon through the configured provisioning method. systemd credentials are scoped to the unit, so use the same credential in an offline maintenance unit or supply an owner-only key file for maintenance.

```sh
mpd --profile /path/to/profile vault init
mpd --profile /path/to/profile vault backup /path/to/vault.backup
mpd --profile /path/to/profile vault rotate --new-key-file /secure/path/next-key
mpd --profile /path/to/profile vault restore /path/to/vault.backup --backup-key-file /secure/path/backup-key
```

For an upgrade, stop the old daemon with its installed `mpc daemon stop` and run `mpd vault migrate` in place of `vault init`. After rotation, update the daemon's key source before starting it. Restore into a stopped profile and add `--replace` when intentionally replacing its existing Vault. Restore authenticates the backup and encrypts it with the configured key.

A database snapshot and a Vault backup are separate files. Preserve a matching pair and retain the master key for each retained Vault backup in your secret manager. Use `mpd recovery` for the database and `mpd vault restore` for credentials.

## Build

```sh
pnpm package:minimal
pnpm package:full
pnpm package:graphic-only
```

`minimal` is a zip of `mpc` and `mpd`. `full` is a desktop installer that includes `mpg`, `mpc`, and `mpd`. `graphic-only` is a desktop installer with `mpg` only. The programs inside each package keep those names. Packages are written under `target/release/bundle`.

`pnpm tauri build` packages the desktop app for the current system.

## Development

```sh
pnpm lint
pnpm format
pnpm typecheck
pnpm test:ui
pnpm test:desktop
pnpm bindings
```

`pnpm bindings` regenerates the desktop TypeScript client and the operation catalog after Rust command or data types change.

This project references the original MoviePilot and complies with its open-source license. It is released under the GNU General Public License version 3 (GPL-3.0). See [LICENSE](LICENSE).
