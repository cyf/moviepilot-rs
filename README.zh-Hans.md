# MoviePilot

[English](README.md)

MoviePilot 是运行在本机的电影、剧集和音乐应用。它发现作品、维护订阅、搜索资源、提交下载，并把完成的文件整理进媒体库。每个配置目录有一个后台服务。桌面应用、`mpc` 命令，以及可选的远程 API 或 MCP 客户端，都连接这个后台服务。

关闭窗口后，MoviePilot 留在系统托盘。**退出桌面客户端**只关闭窗口，自动任务继续运行。**停止后台服务并退出**会同时停止两者。在终端中执行 `mpc daemon stop` 也会停止后台服务。

## 运行

安装 Node.js 26、pnpm 和稳定版 Rust 工具链。桌面应用使用 Chromium Embedded Framework (CEF) 渲染，不需要系统 WebView。Windows 需要 MSVC C++ 生成工具。macOS 需要 Xcode Command Line Tools。Linux 需要 GTK 4、AppIndicator、librsvg、OpenSSL、D-Bus 和 CEF 运行库；具体 apt 包见 `.github/workflows/ci.yml`。无头服务把凭据保存在配置目录内的加密文件中，不需要 Secret Service。桌面客户端可以选择使用 Secret Service（例如 GNOME Keyring）保存它自己的远程服务器令牌。

```sh
pnpm install
pnpm desktop
```

`pnpm dev` 在浏览器中预览界面。连接服务并运行自动任务请使用 `pnpm desktop`。桌面应用会在需要时启动后台服务。

在设置中添加要使用的服务，保存后再测试连接。元数据可以来自 TMDB、Bangumi、AniList、豆瓣、TheTVDB 或 IMDb。下载器可以是 qBittorrent、Transmission 或 rTorrent。设置一个绝对路径的媒体库目录。下载器在另一台机器上时，先在本机挂载它的下载目录，再把远程路径映射到该目录。

完成的文件在可能时使用硬链接；源文件和媒体库不在同一驱动器上时则复制。下载目录中的文件会保留，以便继续做种。整理后的名称会覆盖已有文件时，操作会被拒绝，直到你做出选择。

## Docker

容器只运行后台服务和 `mpc`，不包含桌面应用。推送到默认分支和版本标签时，镜像会发布到 `ghcr.io/<owner>/<repository>`。GHCR 包默认是私有的；拉取镜像的主机无法通过认证时，请修改包的可见性。

```sh
docker run -d --name moviepilot \
  -p 33261:33261 \
  -v moviepilot:/data \
  -e TZ=UTC \
  ghcr.io/<owner>/<repository>:latest
```

配置目录位于 `/data`。命名卷会继承镜像中 `1000:1000` 的属主；使用绑定挂载时，请让 UID 1000 可写。下载目录和媒体库目录需要挂载到容器内的固定路径，并在设置中使用这些容器路径。后台服务把凭据保存在配置目录内的加密存储中，因此容器不需要 D-Bus 或密钥环守护进程。

在运行中的容器内执行 `mpc`：

```sh
docker exec moviepilot mpc --profile /data/profile daemon status
docker exec moviepilot mpc --profile /data/profile operations
```

API 和 MCP 监听默认关闭。通过 `mpc describe rotate_mcp_token` 和 `mpc describe save_mcp_config` 启用，并在发布 33261 端口前把监听地址设为 `0.0.0.0`。后台服务的日志位于 `/data/profile/logs/`，`docker logs` 只显示启动失败信息。

本地构建镜像：

```sh
docker build -t moviepilot .
```

## 桌面连接

启动 MoviePilot 桌面客户端时，可以选择 **本地** 或 **远程**。本地连接此电脑上的后台服务。远程连接需要服务器 URL 和 API 与 MCP 访问令牌。可以在侧栏底部使用 **切换服务端** 更换连接。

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
