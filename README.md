# rustdesk-suite

RustDesk **服务端自研套件**：自研开源的 Pro 控制面 + 开源服务端（hbbs / hbbr），一个仓库统一管理、构建与部署。

| 目录 | 内容 |
| --- | --- |
| [`pro/`](pro/) | **自研 Pro 控制面**（Rust，axum + SQLite，端口 21114）：账号体系、地址簿、设备/分组、策略、审计、OIDC/LDAP、2FA、角色权限、API 令牌、自定义客户端、Web 控制台 |
| [`server/`](server/) | 开源服务端 hbbs（ID/信令：21115/21116/21118）与 hbbr（中继：21117/21119），含可选 Pro 联动补丁（`PRO_API_URL`） |
| `deploy/` | Dockerfile + docker-compose 一键部署（hbbs + hbbr + pro） |
| `scripts/`、`tools/` | 上游同步脚本、联调验证工具 |

**客户端不在本仓库**：请使用开源 RustDesk 客户端
**[rustdesk/rustdesk](https://github.com/rustdesk/rustdesk)**（配合 v1.5.5 验证；客户端无需修改，
把「API 服务器」指向本套件即可获得 Pro 功能）。

## 自研 Pro 控制面 vs 官方 RustDesk Server Pro

官方 RustDesk Server Pro 为闭源商业版；本仓库的 `pro/` 是**独立自研的开源实现**（AGPL-3.0，Rust），
对照官方公开的客户端协议与功能逐项对齐：

| 能力 | 官方 Pro | 自研 Pro（`pro/`） |
| --- | --- | --- |
| 授权 | 闭源商业许可 | **开源 AGPL-3.0** |
| 客户端接入 | 原版客户端配置 API 服务器 | ✅ 相同：原版客户端无需修改 |
| 登录 / 2FA（TOTP、备用码）/ 邮箱验证码 / 找回密码 | ✅ | ✅ |
| OIDC 单点登录 / LDAP | ✅ | ✅（OIDC fail-closed 验签） |
| 地址簿（个人 / 共享 / 授权 / 回收站 / 规则） | ✅ | ✅（访问规则为近似实现） |
| 设备 / 设备组 / 用户组 / 策略下发 | ✅ | ✅ |
| 安全审计（连接 / 文件 / 报警 / 控制台操作） | ✅ | ✅ |
| 角色权限（管理员角色 / 主控角色） | ✅ | ✅ 基础 |
| Web 控制台 | 官方 WebUI | ✅ 内置控制台 `/console`；可选托管官方 WebUI 静态资源（`data/webui/`） |
| API 令牌 / 邀请 / SMTP / 会话录像 / 自定义客户端 / GeoIP 中继 | ✅ | ✅ / 等价实现 |
| 访问控制（需部署才可注册、仅管理员可访问、控制角色等） | ✅ | ✅（经 `server/` 联动补丁在 hbbs 侧执行） |
| 许可证 | 商业授权 | 无需许可证（界面中的许可字段仅作展示） |

## 快速开始

```bash
# 1) 构建
cd server && cargo build --release      # hbbs / hbbr / rustdesk-utils
cd ../pro && cargo build --release      # rustdesk-pro（自研 Pro 控制面）

# 2) 或 Docker 一键起完整服务端
cd deploy && docker compose up -d
#   pro: 21114   hbbs: 21115/21116(tcp+udp)/21118   hbbr: 21117/21119
```

- 首次打开 `http://<server>:21114`（或 `/console` 内置控制台）：默认账号 **admin / test1234**，
  **首次登录后强制修改默认密码**（用户名可选择一并修改）。
- 客户端配置：ID 服务器 / 中继 = `<host>`；Key = hbbs 的 `id_ed25519.pub`；API 服务器 = `http://<host>:21114`。

## Web 控制台

- `/`：若 `data/webui/` 放入了 WebUI 静态资源（官方控制台发布包的 `static/*`），自动托管该 WebUI；
  否则显示内置控制台。
- `/console`：内置控制台（始终可用，按角色权限裁剪导航）。
- 版本更新提示、首次登录改密弹窗等均由后端提供，静态文件保持原样。

## 端口与部署

| 端口 | 协议 | 组件 | 用途 |
| --- | --- | --- | --- |
| **21114** | TCP (HTTP) | pro | 客户端 API + Web 控制台（唯一 HTTP 面，推荐 HTTPS 反代 / WAF 接入） |
| 21115 | TCP | hbbs | NAT 类型测试 |
| **21116** | TCP + UDP | hbbs | ID 注册 / 在线信令 / 打洞（**UDP 必须映射**） |
| 21117 | TCP | hbbr | 中继转发（大流量长连接，直连映射，勿过 WAF） |
| 21118 / 21119 | TCP | hbbs / hbbr | WebSocket 信令 / 中继（仅 Web 客户端使用，可选） |

## 发布

GitHub Releases 提供 Linux 与 Windows 预编译包（`rustdesk-pro-*`、`rustdesk-server-patched-*`），
由 GitHub Actions 自动构建与发布（推送 `v*` 标签触发）。

## 上游同步

```bash
scripts/sync-upstream.sh   # 同步 server/（rustdesk-server 与 hbb_common 快照）
```

## 许可证

AGPL-3.0（与上游 client/server 一致）。
