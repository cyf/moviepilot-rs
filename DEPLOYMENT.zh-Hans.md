# 部署 MoviePilot

[English](DEPLOYMENT.md) · [项目概述](README.zh-Hans.md)

## 独立安装包

在 GitHub Releases 选择 `full`（桌面和后台服务）、`headless`（命令行和后台服务）或 `client`（桌面客户端）。三个版本均提供 ZIP。Windows 和 macOS 提供 `client` 用户安装包，Linux 的 `client` 通过 ZIP 分发。运行 Python 插件时，请安装 Python 3 并在 MoviePilot 中配置解释器路径。[GitHub Releases](https://github.com/cyf/moviepilot-rs/releases)

`full` 和 `headless` 的安装包使用管理员权限安装，注册后台服务、启用开机启动并立即启动。Linux 使用当前系统的 systemd、OpenRC 或 procd。安装后通过系统服务管理器启动、停止或禁用服务。

Linux glibc 版提供 DEB 和 RPM。Musl `headless` 版提供 Alpine 的 APK，以及使用 opkg 的 OpenWrt IPK（`x86_64` 或 `aarch64_generic`）。

机器级数据目录在 Windows 为 `%ProgramData%\MoviePilot`，macOS 为 `/Library/Application Support/MoviePilot`，Linux 为 `/var/lib/moviepilot`。Windows 的 `MoviePilot` 本地组、Linux 的 `moviepilot` 组和 macOS 的 `_moviepilot` 组授予本机超级管理员访问。将需要管理服务的账号加入对应组，重新登录后运行 `mpc init` 创建远程访问使用的第一个账号。

使用 ZIP 独立运行时，可执行 `mpd --profile /path/to/profile`，并用相同的 `--profile` 参数运行 `mpc`。省略参数时使用当前账号的默认数据目录。

## Docker

容器镜像支持 Linux AMD64 和 ARM64。同一提交在 `main` 上通过 Checks 和 CodeQL 后，构建两个架构并统一发布到对应标签。

| `ghcr.io/cyf/moviepilot-rs` 标签 | 镜像                                      |
| -------------------------------- | ----------------------------------------- |
| `latest`、`stable`               | 最新稳定版                                |
| `beta`                           | 最新 Beta                                 |
| `nightly`                        | `main` 上通过检查且容器构建成功的最新提交 |
| `v1.2.3`                         | 指定稳定版本                              |
| `v1.2.3-beta.1`                  | 指定 Beta 版本                            |
| `sha-abcdef0`                    | 指定提交                                  |

发布时在 `main` 上已通过检查的提交打 Git 标签。稳定版使用 `vX.Y.Z`，Beta 使用 `vX.Y.Z-beta` 或 `vX.Y.Z-beta.N`。

将持久化存储挂载到默认配置目录 `/data`。绑定挂载时请让 UID 1000 可写。将下载目录和媒体库目录挂载到容器中，并在设置里填写容器内的路径。使用远程下载器时，将下载器所见的下载路径映射到挂载后的路径。

执行 `docker compose up -d` 即可启动 MoviePilot。后台服务首次运行时自动初始化 Vault，并将生成的主密钥保存在 `/data/vault-key`。使用 `docker compose exec moviepilot mpc init` 创建首个超级管理员。升级或重建容器时请保留数据卷。

离线维护时先停止容器，再用相同镜像启动一个临时容器，挂载相同的数据卷，并执行 `mpd` 的维护命令。

容器默认通过 `/usr/bin/python3` 运行 Python 插件。要使用其他解释器，请在设置中填写解释器路径。

## 远程访问

HTTP 监听默认关闭。可在设置中启用，或通过 `mpc describe save_mcp_config` 查看配置字段。在 Docker 中将监听地址设为 `0.0.0.0:3032`。Compose 默认映射到宿主机的 `127.0.0.1:3032`。HTTPS 反向代理需要使用其他宿主机端口时，在 `.env` 中设置 `PORT`。

远程桌面使用 MoviePilot 用户名和密码登录。REST 和 HTTP MCP 分别使用可撤销的 Bearer 令牌，令牌的操作或工具范围受账号角色限制。在桌面设置或本机的 `mpc accounts --input -` 管理账号和令牌。将本机 MCP 客户端配置为运行 `mpd mcp`。[OpenAPI 规范](packages/core/assets/openapi.yaml)

桌面客户端连接本机后台服务时，桌面通知渠道可以显示系统通知。消息也会保留在通知收件箱中。

## 凭据库

Vault 使用独立的 32 字节随机主密钥。系统级服务和 Docker 在首次启动时自动生成密钥并初始化 Vault。默认密钥保存在配置目录中受权限保护的 `vault-key` 文件内。

| 平台    | 默认密钥路径                                        |
| ------- | --------------------------------------------------- |
| Windows | `%ProgramData%\MoviePilot\vault-key`                |
| macOS   | `/Library/Application Support/MoviePilot/vault-key` |
| Linux   | `/var/lib/moviepilot/vault-key`                     |
| Docker  | `/data/vault-key`                                   |

后台服务启动前会验证已有 Vault。密钥丢失或无效时，请恢复原始密钥。外部密钥来源优先于配置目录内的密钥。密钥文件可以包含 32 字节原始数据或 64 个十六进制字符。

| 部署方式           | 密钥来源                                                                                                                                       |
| ------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------- |
| 桌面或独立后台服务 | 将 `MOVIEPILOT_VAULT_KEY_FILE` 指向受保护的文件。Unix 下使用 `0400` 或 `0600` 权限。Windows 下仅授予后台服务账号和负责恢复的管理员访问权限。   |
| Docker Secret      | 将 Secret 挂载到 `/run/secrets/moviepilot-vault-key`。确保后台服务 UID 可读，并限制文件型 Secret 的源文件权限。                                |
| systemd            | 设置 `LoadCredentialEncrypted=moviepilot-vault-key:/path/to/encrypted-credential`。离线维护使用配置了同一凭据的 unit，或提供受保护的密钥文件。 |
| 密钥管理器         | 文件方式不可用时，通过 `MOVIEPILOT_VAULT_KEY` 注入十六进制密钥。                                                                               |

独立运行时，先停止后台服务并配置密钥来源，再运行 `mpd --profile /path/to/profile vault init`。使用同一密钥启动服务。如果配置目录已有旧版凭据库，配置新密钥后运行 `mpd --profile /path/to/profile vault migrate`。

### 备份与恢复

保留相互对应的数据库快照和加密凭据库备份，并单独保管每份备份所用的主密钥。完整的配置目录文件备份包含主密钥，需要妥善保护。用 `mpd --profile /path/to/profile recovery --help` 查看数据库恢复命令。

Compose 部署可将密钥单独备份到受保护的文件：

```sh
(umask 077; set -C; docker compose exec -T moviepilot \
  cat /data/vault-key > /secure/path/moviepilot-vault-key)
```

恢复丢失的默认密钥，或导入现有 Docker Secrets 部署使用的密钥时，先停止后台服务，再恢复原始密钥文件：

```sh
docker compose stop moviepilot
docker compose run --rm --no-deps -T --entrypoint sh moviepilot -ec '
  umask 077
  set -C
  cat > /data/vault-key
' < /secure/path/moviepilot-vault-key
docker compose up -d
```

维护凭据库时，停止后台服务并配置当前主密钥。

```sh
mpd --profile /path/to/profile vault backup /path/to/vault.backup
mpd --profile /path/to/profile vault rotate --new-key-file /secure/path/next-key
mpd --profile /path/to/profile vault restore /path/to/vault.backup --backup-key-file /secure/path/backup-key
```

轮换完成后，保存原密钥以便恢复对应备份，并在重启前将受保护的 `vault-key` 文件替换为新密钥，或更新外部密钥来源。备份使用不同的主密钥时，指定 `--backup-key-file`。恢复并覆盖现有凭据库时，添加 `--replace`。
