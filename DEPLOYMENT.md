# Deploy MoviePilot

[简体中文](DEPLOYMENT.zh-Hans.md) · [Project overview](README.md)

## Standalone packages

Download `full` for the desktop and daemon, `headless` for the CLI and daemon, or `client` for the desktop client. All three editions provide ZIP archives. Windows and macOS also offer per-user client installers. Install Python 3 and set its path in MoviePilot to run Python plugins. [GitHub Releases](https://github.com/cyf/moviepilot-rs/releases)

The `full` and `headless` installers install system-wide, register and enable the daemon service, and start it immediately. Linux installers use the host's systemd, OpenRC, or procd service manager. Use the native service manager to start, stop, or disable the daemon.

On Linux, glibc installers use DEB or RPM. Musl `headless` installers use APK for Alpine and IPK for OpenWrt with opkg (`x86_64` or `aarch64_generic`).

The service profile is `%ProgramData%/MoviePilot` on Windows, `/Library/Application Support/MoviePilot` on macOS, and `/var/lib/moviepilot` on Linux. Use the local `MoviePilot` group on Windows, `_moviepilot` on macOS, or `moviepilot` on Linux to grant local super-admin access. Sign in again after adding a user to the group, then run `mpc init` to create the first account for remote login.

For a standalone ZIP deployment, start `mpd --profile /path/to/profile` and pass the same profile to `mpc`. The default is the current user's profile.

## Docker

Images support Linux AMD64 and ARM64. Both architectures are built after the same commit passes Checks and CodeQL on `main` and published together under each tag.

| Tag on `ghcr.io/cyf/moviepilot-rs` | Image                                                             |
| ---------------------------------- | ----------------------------------------------------------------- |
| `latest`, `stable`                 | Latest stable release                                             |
| `beta`                             | Latest beta release                                               |
| `nightly`                          | Newest checked commit on `main` with a successful container build |
| `v1.2.3`                           | Specific stable release                                           |
| `v1.2.3-beta.1`                    | Specific beta release                                             |
| `sha-abcdef0`                      | Specific commit                                                   |

For a release, apply a Git tag to a checked commit on `main`. Use `vX.Y.Z` for stable and `vX.Y.Z-beta` or `vX.Y.Z-beta.N` for beta.

Mount persistent storage at `/data`, the default profile directory. A bind mount must be writable by UID 1000. Mount the downloader and library directories inside the container, then configure the paths MoviePilot can see. For a remote downloader, map each remote download path to its mounted path.

Compose uses `nightly` by default. Copy `.env.example` to `.env` and set `VERSION` to the image tag you want. Each `docker compose up -d` pulls the selected tag before starting MoviePilot.

The daemon initializes the Vault and saves its generated master key at `/data/vault-key` on the first start. Create the first administrator with `docker compose exec moviepilot mpc init`. Keep the data volume when upgrading or recreating containers.

For offline maintenance, stop the container and run the `mpd` maintenance command in a temporary container with the same image and data mount.

The container uses `/usr/bin/python3` for Python plugins. Set the Python interpreter path in Settings to use a different interpreter.

## Remote access

In Docker, the daemon listens on `0.0.0.0:3032` after you create the first administrator. Saved settings take precedence. Outside Docker, enable the listener in **Remote API and MCP**. REST, HTTP MCP and media server callbacks share one port. To accept callbacks, enable them separately, set a callback token and use `/callback/` with the `X-API-Key` header.

Compose publishes HTTP on the Docker host at `127.0.0.1:3032`. Set `PORT` in `.env` to change the host port. For Cloudflare Tunnel running on the host, set the service URL to `http://127.0.0.1:3032` and sign in through the tunnel's public HTTPS URL. The proxy can preserve the public `Host` header. If `cloudflared` shares the Compose network, use `http://moviepilot:3032` as the service URL.

The daemon uses the socket peer as the client IP unless that peer is trusted to supply `X-Forwarded-For`. In Docker, the defaults are the detected default gateways, `127.0.0.0/8` and `::1/128`. Other deployments trust no proxies by default. To replace the defaults, set `trusted_proxies` to a comma-separated list of proxy IP addresses or CIDRs, for example `trusted_proxies=172.18.0.5,127.0.0.0/8,::1/128`. Use the address of your own proxy. Set `trusted_proxies=` to ignore forwarded addresses. Recreate the container after changing `.env`.

The daemon reads the chain from right to left and stops at the first untrusted address. Only trust proxies that append or replace the client address. The resolved IP is available in HTTP debug logs.

Check the listener on the Docker host with the following commands. Replace `3032` in the URL if you changed `PORT`. An unauthenticated request returns HTTP 401 when the server is reachable.

```sh
docker compose exec moviepilot mpc call mcp_state
curl -i --max-time 5 http://127.0.0.1:3032/api/v1/status
```

Remote desktop users sign in with a MoviePilot username and password. REST and HTTP MCP use separate, revocable bearer tokens scoped to the operations or tools allowed by the account role. Manage accounts and tokens in the desktop settings or use `mpc accounts --input -` locally. The operating system authorizes local CLI, desktop, and stdio MCP access. Point a local MCP client at `mpd mcp`. [OpenAPI specification](packages/core/assets/openapi.yaml)

The Desktop notification channel displays system notifications while MoviePilot Desktop is connected to the local daemon. Messages remain available in the notification inbox.

## Credential Vault

The Vault uses an independent random 32-byte master key. Installed system services and Docker generate the key and initialize the Vault on the first start. By default, the key is stored in the protected `vault-key` file in the profile directory.

| Platform | Default managed key path                            |
| -------- | --------------------------------------------------- |
| Windows  | `%ProgramData%/MoviePilot/vault-key`                |
| macOS    | `/Library/Application Support/MoviePilot/vault-key` |
| Linux    | `/var/lib/moviepilot/vault-key`                     |
| Docker   | `/data/vault-key`                                   |

The daemon authenticates an existing Vault before starting. If its key is missing or invalid, restore the original key. External key sources take precedence over the profile key. A key file may contain 32 raw bytes or 64 hexadecimal characters.

| Deployment                   | Key source                                                                                                                                                                              |
| ---------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Desktop or standalone daemon | Set `MOVIEPILOT_VAULT_KEY_FILE` to a protected file. Use mode `0400` or `0600` on Unix. On Windows, grant access to the daemon account and the administrators responsible for recovery. |
| Docker Secret                | Mount a secret at `/run/secrets/moviepilot-vault-key`. Give the daemon UID access and restrict permissions on a file-backed secret at its source.                                       |
| systemd                      | Set `LoadCredentialEncrypted=moviepilot-vault-key:/path/to/encrypted-credential`. Use the same credential in an offline maintenance unit, or supply a protected key file.               |
| Secret manager               | Inject the hexadecimal key through `MOVIEPILOT_VAULT_KEY` if file provisioning is unavailable.                                                                                          |

For standalone daemon deployments, stop the daemon and configure the key source before running `mpd --profile /path/to/profile vault init`. Start the daemon with the same key. For a profile with an older Vault, run `mpd --profile /path/to/profile vault migrate` with the new key configured.

### Backup and recovery

Keep a matching database snapshot and encrypted Vault backup. Retain the key for each Vault backup separately. Full filesystem backups of the profile include the master key and require suitable protection. Use `mpd --profile /path/to/profile recovery --help` for database recovery.

For Compose, save the key to a protected file independently of the data backup:

```sh
(umask 077; set -C; docker compose exec -T moviepilot \
  cat /data/vault-key > /secure/path/moviepilot-vault-key)
```

To restore a missing default key, or import the key from an existing deployment using Docker Secrets, stop the daemon and restore the original file:

```sh
docker compose stop moviepilot
docker compose run --rm --no-deps -T --entrypoint sh moviepilot -ec '
  umask 077
  set -C
  cat > /data/vault-key
' < /secure/path/moviepilot-vault-key
docker compose up -d
```

Run Vault maintenance with the daemon stopped and the active key configured.

```sh
mpd --profile /path/to/profile vault backup /path/to/vault.backup
mpd --profile /path/to/profile vault rotate --new-key-file /secure/path/next-key
mpd --profile /path/to/profile vault restore /path/to/vault.backup --backup-key-file /secure/path/backup-key
```

After rotating, retain the previous key for its backups and replace the protected `vault-key` file with the new key, or update the external key source, before restarting. Supply `--backup-key-file` when the backup was encrypted with a different key. Add `--replace` when restoring over an existing Vault.
