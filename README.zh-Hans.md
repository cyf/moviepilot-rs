# MoviePilot

[English](README.md)

MoviePilot 是一款可自行部署的媒体自动化应用，支持电影、剧集和音乐。它可以帮你发现作品、管理订阅、搜索站点与索引器、提交下载任务，并将下载完成的文件整理到媒体库中；同时支持定时工作流与插件扩展。

桌面端支持 Windows、macOS 和 Linux。每个配置目录由一个独立的后台服务（`mpd`）负责运行自动化任务——即使关闭桌面窗口，后台任务也会继续执行，并同时为桌面端（`mpg`）、命令行（`mpc`）、REST API 和 MCP 客户端提供服务。

## 安装与部署

### 桌面端与独立安装包

可在 [GitHub Releases](https://github.com/cyf/moviepilot-rs/releases) 下载预构建包：

- **`full`**：桌面端 + 后台服务 + 命令行（适合本机完整使用）。
- **`client`**：仅桌面客户端（用于连接远程后台服务）。
- **`headless`**：仅后台服务 + 命令行（适合无桌面环境的服务器；Linux 提供 glibc 和 musl 两种构建）。

三个版本均提供 ZIP 压缩包；Windows 和 macOS 另提供安装程序；Linux 提供 DEB/RPM（glibc），以及适用于 Alpine 的 APK 和 OpenWrt 的 IPK（musl `headless`）。

- **系统级安装包（`full` / `headless`）**：会自动注册并启动系统服务（`systemd`、`OpenRC`、`procd`、`launchd` 或 Windows 服务）。默认配置目录为 `%ProgramData%/MoviePilot`（Windows）、`/Library/Application Support/MoviePilot`（macOS）或 `/var/lib/moviepilot`（Linux）。将你的系统账号加入 `MoviePilot`（Windows）、`_moviepilot`（macOS）或 `moviepilot`（Linux）用户组即可获得本机管理权限；随后运行 `mpc init` 创建首个远程登录管理员账号。
- **ZIP 独立运行**：手动执行 `mpd --profile /path/to/profile` 启动服务（运行 `mpc` 时也需传入相同的 `--profile`）。省略时默认使用当前用户的数据目录。
- **Python 插件**：如需运行 Python 插件，请安装 Python 3.10+ 并在设置中填写解释器路径。

### Docker 部署

容器镜像支持 `linux/amd64` 和 `linux/arm64`，发布在 `ghcr.io/cyf/moviepilot-rs`：

| 标签               | 说明                          |
| ------------------ | ----------------------------- |
| `latest`、`stable` | 最新稳定版                    |
| `beta`             | 最新预览版                    |
| `nightly`          | `main` 分支通过检查的最新构建 |
| `vX.Y.Z`           | 指定版本                      |
| `sha-abcdef0`      | 指定提交                      |

使用 `docker run` 快速启动：

```sh
docker run -d \
  --name moviepilot \
  -p 127.0.0.1:3032:3032 \
  -v moviepilot:/data \
  ghcr.io/cyf/moviepilot-rs:nightly

docker exec -it moviepilot mpc init
```

或使用 Docker Compose（配合仓库内的 `docker-compose.yml` 和 `.env.example`）：

1. 将 `.env.example` 复制为 `.env`，按需修改 `VERSION` 或 `PORT`。
2. 启动容器并创建首个管理员账号：

   ```sh
   docker compose up -d
   docker compose exec moviepilot mpc init
   ```

Docker 注意事项：

- 持久化数据保存在 `/data`。使用宿主机目录挂载时，请确保 UID `1000` 拥有写入权限。
- 请将下载目录和媒体库目录挂载到容器内，并在设置中填写容器内路径。如果下载器部署在容器外，请在设置中配置路径映射。
- 镜像已内置 `/usr/bin/python3` 用于运行 Python 插件。
- 需要执行离线维护（`mpd vault` 或 `mpd recovery`）时，请先停止容器，再用同一镜像挂载相同数据卷运行临时容器执行命令。

## 远程访问与 API

在 Docker 中创建管理员账号后，后台服务默认监听 `0.0.0.0:3032`（Compose 默认仅映射到宿主机的 `127.0.0.1:3032`）。非 Docker 部署可在桌面端的 **设置 → 远程 API 与 MCP** 中开启监听。

REST（`/api/v1/...`）、Streamable HTTP MCP（`/mcp`）和媒体服务器回调（`/callback/...`）共用同一个端口：

- **远程桌面登录**：使用 MoviePilot 用户名和密码登录。
- **API 与 HTTP MCP**：使用各自独立、可随时吊销的 Bearer 令牌，权限受账号角色限制（在设置或通过 `mpc accounts --input -` 管理）。接口规范见 [OpenAPI 文档](packages/core/assets/openapi.yaml)。
- **本地 stdio MCP**：将本地 MCP 客户端配置为执行 `mpd mcp`。
- **媒体服务器回调**：需单独启用回调并设置令牌，请求 `/callback/` 时通过 `X-API-Key` 请求头传递。
- **反向代理**：Docker 环境下，`trusted_proxies` 默认信任 Docker 网关与本地回环地址（`127.0.0.0/8`、`::1/128`）。可在 `.env` 中通过逗号分隔的 IP/CIDR 覆盖，或设为空值以禁用 `X-Forwarded-For`。非 Docker 部署默认不信任任何代理。

可在宿主机检查服务是否连通（未携带认证信息时返回 HTTP `401` 即表示服务正常）：

```sh
curl -i --max-time 5 http://127.0.0.1:3032/api/v1/status
```

## 凭据库（Vault）与备份

应用保存的敏感凭据（API 密钥、密码、Cookie、机器人令牌等）均使用独立的 32 字节主密钥加密。系统服务与 Docker 首次启动时会自动在配置目录生成 `vault-key`：

- **Windows**：`%ProgramData%/MoviePilot/vault-key`
- **macOS**：`/Library/Application Support/MoviePilot/vault-key`
- **Linux**：`/var/lib/moviepilot/vault-key`
- **Docker**：`/data/vault-key`

也可以通过外部方式提供主密钥（优先级高于配置目录内的密钥文件）：

- **`MOVIEPILOT_VAULT_KEY_FILE`**：指向包含 32 字节原始数据或 64 位十六进制字符的密钥文件（Unix 下请设为 `0400` 或 `0600` 权限）。
- **`MOVIEPILOT_VAULT_KEY`**：通过环境变量直接传入 64 位十六进制密钥。
- **Docker Secret**：挂载到 `/run/secrets/moviepilot-vault-key`。
- **systemd**：配置 `LoadCredentialEncrypted=moviepilot-vault-key:/path/to/encrypted-credential`。

请务必将 `vault-key` 与数据目录分开备份。独立 ZIP 部署在首次启动 `mpd` 前需先初始化凭据库：

```sh
mpd --profile /path/to/profile vault init
```

常用维护命令（请在停止 `mpd` 后执行）：

```sh
# 备份、轮换或恢复凭据库
mpd --profile /path/to/profile vault backup /path/to/vault.backup
mpd --profile /path/to/profile vault rotate --new-key-file /secure/path/next-key
mpd --profile /path/to/profile vault restore /path/to/vault.backup --backup-key-file /secure/path/backup-key

# 检查或恢复数据库快照
mpd --profile /path/to/profile recovery --help
```

## 从源码构建

环境要求：

- 最新 LTS 版 Node.js 与 `pnpm`
- `rust-toolchain.toml` 指定的 Rust 工具链
- Windows：MSVC C++ 生成工具 | macOS：Xcode Command Line Tools | Linux：系统依赖见 [ci.yml](.github/workflows/ci.yml)

```sh
pnpm install --frozen-lockfile
pnpm desktop
```

### 目录结构与常用命令

- `packages/core`：核心自动化引擎、数据库、各服务适配器与 HTTP/MCP 服务
- `packages/runtime`：后台服务生命周期管理、本地 IPC 与系统服务集成
- `apps/cli`：`mpc` 命令行、`mpd` 后台服务与 `mp-install` 服务安装工具
- `apps/desktop`：Tauri 3 + React + Fluent UI v9 桌面应用（`mpg`）
- `packages/sdk`：Rust 插件 SDK（`moviepilot-sdk`）
- `packages/compat`：Python 3.10+ 插件兼容桥（[说明文档](packages/compat/README.md)）

| 任务                           | 命令                                                                  |
| ------------------------------ | --------------------------------------------------------------------- |
| 在浏览器中调试前端             | `pnpm dev`                                                            |
| 启动完整桌面端（开发模式）     | `pnpm desktop`                                                        |
| 构建命令行与后台服务           | `pnpm cli:build`                                                      |
| 查看支持的命令行操作           | `mpc operations`                                                      |
| 运行 Rust 测试                 | `cargo test --workspace --exclude moviepilot-desktop`                 |
| 运行桌面 UI 测试（Playwright） | `pnpm test:ui`                                                        |
| 运行 Windows 原生冒烟测试      | `pnpm test:desktop`                                                   |
| 格式化、代码检查与类型检查     | `pnpm format`、`pnpm lint`、`pnpm typecheck`                          |
| 重新生成 TS/JSON 绑定          | `pnpm bindings`                                                       |
| 打包各发行版                   | `pnpm package:headless` / `pnpm package:client` / `pnpm package:full` |

## 许可证

本项目上游为原版 [MoviePilot](https://github.com/jxxghp/MoviePilot)，并遵守相同的开源协议：**GNU 通用公共许可证第 3 版（GPL-3.0）**（[LICENSE.md](LICENSE.md)）。
