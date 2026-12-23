# MoviePilot

[English](README.md)

MoviePilot 是可自行部署的媒体自动化应用，支持电影、剧集和音乐。它可以发现作品、跟踪订阅、搜索资源、提交下载，并将完成的下载整理到媒体库。你可以设置定时工作流，或通过插件扩展功能。

桌面应用支持 Windows、macOS 和 Linux，可以管理本机后台服务，也可以连接另一台机器上的服务。每个配置目录由一个后台服务运行任务，并为桌面、命令行、REST API 和 MCP 客户端提供服务。

## 快速开始

### 桌面

在本机运行 MoviePilot 时选择 `full`，连接已有后台服务时选择 `client`。无桌面环境的服务器可使用 `headless`。Linux 的 `headless` 包提供 glibc 和 musl 两种版本，桌面包使用 glibc。[GitHub Releases](https://github.com/cyf/moviepilot-rs/releases)

从源码构建时，按以下步骤操作。

安装最新 LTS 版 Node.js、pnpm 和 `rust-toolchain.toml` 指定的 Rust 工具链。Windows 需要 MSVC C++ 生成工具，macOS 需要 Xcode Command Line Tools。Linux 的构建和运行依赖见 CI 配置。[Linux 依赖](.github/workflows/ci.yml)

```sh
pnpm install --frozen-lockfile
pnpm desktop
```

首次打开本地配置时创建超级管理员。配置元数据服务、下载器和媒体库目录后，即可开始自动下载和整理。独立运行的部署需要初始化凭据库。[凭据库设置](DEPLOYMENT.zh-Hans.md#凭据库)

### Docker

启动后台服务并创建超级管理员。后台服务会自动初始化凭据库。

```sh
docker run -d --name moviepilot -p 127.0.0.1:3032:3032 -v moviepilot:/data ghcr.io/cyf/moviepilot-rs:nightly
docker exec -it moviepilot mpc init
```

稳定版使用 `latest` 或 `stable`，预览版使用 `beta`，`nightly` 跟踪 `main` 上通过检查的构建。固定版本、目录挂载、远程访问和备份步骤见部署指南。[部署指南](DEPLOYMENT.zh-Hans.md)

## 开发

`packages/core` 是自动化引擎，`packages/runtime` 管理后台服务和本地通信，`apps/cli` 提供命令行和后台服务程序，`apps/desktop` 是 Tauri 和 React 桌面应用。Rust 插件 SDK 在 `packages/sdk`。[Python 插件兼容桥](packages/compat/README.md) · [OpenAPI 规范](packages/core/assets/openapi.yaml)

| 任务                                | 命令                                                  |
| ----------------------------------- | ----------------------------------------------------- |
| 在浏览器中预览界面                  | `pnpm dev`                                            |
| 构建命令行和后台服务                | `pnpm cli:build`                                      |
| 查看命令行支持的操作                | `mpc operations`                                      |
| 运行 Rust 测试                      | `cargo test --workspace --exclude moviepilot-desktop` |
| 运行桌面界面测试                    | `pnpm test:ui`                                        |
| 对 Windows 原生调试构建运行冒烟测试 | `pnpm test:desktop`                                   |
| 格式化、检查代码和类型              | `pnpm format`、`pnpm lint`、`pnpm typecheck`          |
| 修改 Rust 操作或类型后重新生成绑定  | `pnpm bindings`                                       |
| 打包 `mpc` 和 `mpd`，用于无桌面环境 | `pnpm package:headless`                               |
| 打包 `mpg`，用于连接已有的后台服务  | `pnpm package:client`                                 |
| 一起打包 `mpg`、`mpc` 和 `mpd`      | `pnpm package:full`                                   |

## 许可证

本项目基于 MoviePilot，使用 GNU 通用公共许可证第 3 版发布。[许可证](LICENSE.md)
