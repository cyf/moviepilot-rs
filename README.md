# MoviePilot

[简体中文](README.zh-Hans.md)

MoviePilot is a self-hosted media automation app for movies, TV series, and music. It discovers titles, tracks subscriptions, searches for releases, sends them to your downloader, and organizes completed downloads. You can schedule workflows and extend the app with plugins.

The desktop app runs on Windows, macOS, and Linux. It can manage a local daemon or connect to one on another machine. A single daemon per profile keeps jobs running and serves the desktop, CLI, REST API, and MCP clients.

## Quick start

### Desktop

Choose the `full` package to run MoviePilot locally or the `client` package to connect to an existing daemon. For servers without a desktop, use `headless`. Linux `headless` packages support glibc and musl. The desktop packages use glibc on Linux. [GitHub Releases](https://github.com/cyf/moviepilot-rs/releases)

To build from source, follow the steps below.

Install the latest Node.js LTS, pnpm, and the Rust toolchain pinned in `rust-toolchain.toml`. Windows requires the MSVC C++ build tools. macOS requires Xcode Command Line Tools. Linux build and runtime packages are listed in CI. [Linux dependencies](.github/workflows/ci.yml)

```sh
pnpm install --frozen-lockfile
pnpm desktop
```

Create the first administrator when you open a local profile. Configure your metadata provider, downloader, and library directory to start automating downloads. Standalone deployments require Vault setup. [Vault setup](DEPLOYMENT.md#credential-vault)

### Docker

Start the daemon and create the first administrator. The daemon initializes its Vault automatically.

```sh
docker run -d --name moviepilot -p 127.0.0.1:3032:3032 -v moviepilot:/data ghcr.io/cyf/moviepilot-rs:nightly
docker exec -it moviepilot mpc init
```

The registry offers `latest` and `stable` for stable releases, `beta` for previews, and `nightly` for checked builds from `main`. See the deployment guide for exact tags, storage mounts, remote access, and backups. [Deployment guide](DEPLOYMENT.md)

## Develop

The automation engine lives in `packages/core`, daemon lifecycle and local communication in `packages/runtime`, CLI and daemon binaries in `apps/cli`, and the Tauri and React desktop in `apps/desktop`. The Rust plugin SDK lives in `packages/sdk`. [Python plugin bridge](packages/compat/README.md) · [OpenAPI specification](packages/core/assets/openapi.yaml)

| Task                                                        | Command                                               |
| ----------------------------------------------------------- | ----------------------------------------------------- |
| Open the UI in a browser                                    | `pnpm dev`                                            |
| Build the CLI and daemon                                    | `pnpm cli:build`                                      |
| Discover CLI operations                                     | `mpc operations`                                      |
| Run Rust tests                                              | `cargo test --workspace --exclude moviepilot-desktop` |
| Run desktop UI tests                                        | `pnpm test:ui`                                        |
| Smoke-test a native Windows debug build                     | `pnpm test:desktop`                                   |
| Check formatting and types                                  | `pnpm format`, `pnpm lint`, `pnpm typecheck`          |
| Regenerate bindings after changing Rust operations or types | `pnpm bindings`                                       |
| Package `mpc` and `mpd` for headless hosts                  | `pnpm package:headless`                               |
| Package `mpg` for connecting to a daemon                    | `pnpm package:client`                                 |
| Package `mpg`, `mpc`, and `mpd` together                    | `pnpm package:full`                                   |

## License

This project is based on MoviePilot and is distributed under the GNU General Public License v3.0. [License](LICENSE.md)
