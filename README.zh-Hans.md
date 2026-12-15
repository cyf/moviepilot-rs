# MoviePilot

[English](README.md)

MoviePilot 是运行在本机的电影、剧集和音乐应用。它发现作品、维护订阅、搜索资源、提交下载，并把完成的文件整理进媒体库。每个配置目录有一个后台服务。桌面应用、`mpc` 命令，以及可选的远程 API 或 MCP 客户端，都连接这个后台服务。

关闭窗口后，MoviePilot 留在系统托盘。**退出桌面客户端**只关闭窗口，自动任务继续运行。**停止后台服务并退出**会同时停止两者。在终端中执行 `mpc daemon stop` 也会停止后台服务。

## 运行

安装 Node.js 26、pnpm 和稳定版 Rust 工具链。桌面应用使用 Chromium Embedded Framework (CEF) 渲染，不需要系统 WebView。Windows 需要 MSVC C++ 生成工具。macOS 需要 Xcode Command Line Tools。Linux 需要 GTK 4、AppIndicator、librsvg、OpenSSL、D-Bus 和 CEF 运行库；具体 apt 包见 `.github/workflows/ci.yml`。桌面客户端通过系统凭据库保存远程访问令牌。保存集成凭据前，请为后台服务配置凭据库主密钥。

```sh
pnpm install
pnpm desktop
```

`pnpm dev` 在浏览器中预览界面。连接服务并运行自动任务请使用 `pnpm desktop`。桌面应用会在需要时启动后台服务。

在设置中添加要使用的服务，保存后再测试连接。元数据可以来自 TMDB、Bangumi、AniList、豆瓣、TheTVDB 或 IMDb。下载器可以是 qBittorrent、Transmission 或 rTorrent。设置一个绝对路径的媒体库目录。下载器在另一台机器上时，先在本机挂载它的下载目录，再把远程路径映射到该目录。

完成的文件在可能时使用硬链接；源文件和媒体库不在同一驱动器上时则复制。下载目录中的文件会保留，以便继续做种。整理后的名称会覆盖已有文件时，操作会被拒绝，直到你做出选择。

## Docker

容器运行后台服务和 `mpc`。同一提交在 `main` 上通过 Checks 和 CodeQL 后，才会构建镜像并上传到 `ghcr.io/cyf/moviepilot-rs`。

| 镜像标签           | 版本                                      |
| ------------------ | ----------------------------------------- |
| `latest`、`stable` | 最新稳定版                                |
| `beta`             | 最新 Beta                                 |
| `nightly`          | `main` 上通过检查且容器构建成功的最新提交 |
| `v1.2.3`           | 指定稳定版本                              |
| `v1.2.3-beta.1`    | 指定 Beta 版本                            |
| `sha-abcdef0`      | 指定提交                                  |

稳定版使用 `vX.Y.Z`，Beta 使用 `vX.Y.Z-beta` 或 `vX.Y.Z-beta.N`。请将 Git 版本标签打在 `main` 上已通过检查的提交。

```sh
docker run -d --name moviepilot \
  -p 33261:33261 \
  -v moviepilot:/data \
  -e TZ=UTC \
  ghcr.io/cyf/moviepilot-rs:nightly
```

配置目录位于 `/data`。命名卷会继承镜像中 `1000:1000` 的属主；使用绑定挂载时，请让 UID 1000 可写。下载目录和媒体库目录需要挂载到容器内的固定路径，并在设置中使用这些容器路径。使用需要凭据的集成时，请将凭据库主密钥作为 Docker Secret 挂载。

在运行中的容器内执行 `mpc`：

```sh
docker exec moviepilot mpc --profile /data/profile daemon status
docker exec moviepilot mpc --profile /data/profile operations
```

首次启动后，执行 `docker exec -it moviepilot mpc --profile /data/profile init` 创建超级管理员。API 和 MCP 监听默认关闭。运行 `mpc describe save_mcp_config` 查看配置字段。发布 33261 端口时将监听地址设为 `0.0.0.0`，远程桌面登录通过 HTTPS 反向代理。后台服务日志位于 `/data/profile/logs/`。

本地构建镜像：

```sh
docker build -t moviepilot .
```

## 桌面连接

启动 MoviePilot 桌面客户端时，可以选择 **本地** 或 **远程**。本地连接使用后台服务所属的操作系统账号。首次启动时，在本地桌面输入用户名和密码创建超级管理员，或在终端运行 `mpc init`。后台服务会在初始化后自动启动业务。远程连接使用服务器 URL 和 MoviePilot 用户名、密码。可以在侧栏底部使用 **切换服务端** 更换连接。

打开 **服务与连接 → 账号与访问令牌**，创建账号、分配角色、禁用账号或签发和撤销令牌。REST 和 HTTP MCP 使用各自的 Bearer 令牌。REST 令牌指定允许的操作名，MCP 令牌指定允许的工具名。管理员令牌可使用 `compatibility_api` 范围访问兼容 REST 接口。在本机运行 `mpc accounts --input -`，然后通过标准输入传入 `{"type":"list"}`，即可列出账号。

## 命令行

`mpc` 与桌面应用使用同一个配置目录和后台服务。

```sh
cargo install --path apps/cli --locked
mpc operations
mpc describe subscriptions
mpc call dashboard
mpc daemon status
```

`mpc daemon start` 会启动后台服务，或连上已经在运行的服务。`mpc daemon status` 只报告状态。使用 `--profile` 指定默认应用数据目录以外的配置目录。

`pnpm cli:build` 把 `mpc` 和 `mpd` 写到 `target/release/`。`mpd` 是后台服务。`mpd mcp` 把选定的操作提供给本机 MCP 客户端。已保存的远程 API 和 MCP 监听在后台服务启动时一并启动，未启用前保持关闭。

`mpd service install` 可以为机器配置目录注册可选的开机服务。日常使用不会安装它。

## 凭据库

保存集成凭据前，先初始化凭据库。使用独立生成的 32 字节随机主密钥。

- 将 `MOVIEPILOT_VAULT_KEY_FILE` 指向配置目录之外的受保护密钥文件。文件可包含 32 字节原始数据或 64 个十六进制字符。Unix 下使用 `0400` 或 `0600` 权限。Windows 下仅向后台服务账户和负责恢复的管理员授予访问权限。
- 在容器中将 Docker Secret 挂载到 `/run/secrets/moviepilot-vault-key`，并设置为后台服务账户所有且仅该账户可读。
- 在 systemd 服务中使用 `LoadCredentialEncrypted=moviepilot-vault-key:/path/to/encrypted-credential`。
- 由密钥管理器向后台服务进程注入十六进制格式的 `MOVIEPILOT_VAULT_KEY`。

在后台服务停止时运行以下命令，并为离线命令提供对应的密钥。

```sh
mpd --profile /path/to/profile vault init
mpd --profile /path/to/profile vault backup /path/to/vault.backup
mpd --profile /path/to/profile vault rotate --new-key-file /secure/path/next-key
mpd --profile /path/to/profile vault restore /path/to/vault.backup --backup-key-file /secure/path/backup-key
```

升级时，先用已安装版本的 `mpc daemon stop` 停止服务，再运行 `mpd vault migrate`。轮换后先更新后台服务的密钥来源，再启动服务。需要覆盖现有凭据库时，为恢复命令添加 `--replace`。

分别保存数据库快照、对应的凭据库备份和备份使用的主密钥。用 `mpd recovery` 恢复数据库，用 `mpd vault restore` 恢复凭据。

## 构建

```sh
pnpm package:minimal
pnpm package:full
pnpm package:graphic-only
```

`minimal` 是包含 `mpc` 和 `mpd` 的压缩包。`full` 是包含 `mpg`、`mpc` 和 `mpd` 的桌面安装包。`graphic-only` 是只含 `mpg` 的桌面安装包。包内程序仍使用这些名称。安装包写在 `target/release/bundle`。

`pnpm tauri build` 为当前系统打包桌面应用。

## 开发

```sh
pnpm lint
pnpm format
pnpm typecheck
pnpm test:ui
pnpm test:desktop
pnpm bindings
```

修改 Rust 命令或数据类型后，运行 `pnpm bindings` 重新生成桌面端 TypeScript 客户端和操作目录。

本项目参考了原版 MoviePilot，并遵守其开源协议。本项目使用 GNU 通用公共许可证第 3 版（GPL-3.0）。见 [LICENSE](LICENSE)。
