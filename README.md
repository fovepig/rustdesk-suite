# rustdesk-suite

一体化 RustDesk 套件单仓库（布局参考 CrossDesk）：**开源客户端 + 开源服务端 + 自研开源 Pro 控制面**，一个仓库统一管理、统一构建、统一部署。

| 目录 | 内容 | 来源 | 版本快照 |
| --- | --- | --- | --- |
| [`client/`](client/) | RustDesk 桌面/移动客户端（Rust 核心 + Flutter UI + scrap 采集/编解码） | [rustdesk/rustdesk](https://github.com/rustdesk/rustdesk) | v1.5.5, 2026-12-31 (087d754) |
| [`server/`](server/) | 开源服务端：hbbs（ID/信令）、hbbr（中继）、rustdesk-utils | [rustdesk/rustdesk-server](https://github.com/rustdesk/rustdesk-server) | v1.1.17, 2026-12-29 (27dc6db) |
| [`pro/`](pro/) | **自研 Pro 控制面**：REST API(21114) + Web 控制台 + 官方 WebUI 兼容层 + 地址簿/用户/分组/审计/OIDC/LDAP/客户端生成 | 本项目原创（AGPL-3.0） | v0.9.2 |
| `deploy/` | Dockerfile + docker-compose 一键部署（hbbs + hbbr + pro） | 本项目 | — |
| `scripts/` | 上游同步脚本、构建脚本 | 本项目 | — |

`libs/hbb_common`（线上协议 protobuf / 加密流 / TCP/UDP/WS/WebRTC 公共库，来自
[rustdesk/hbb_common](https://github.com/rustdesk/hbb_common) @ 4cf6fa7）已 vendor 进
`client/libs/hbb_common/` 与 `server/libs/hbb_common/`（去 submodule，开箱即可 `cargo build`）。

## 这套组合能干什么

- **基础远控**（上游开源）：ID 注册、打洞直连（UDP/TCP/IPv6/WebRTC 竞速）、hbbr 中继、
  端到端 NaCl 加密、文件传输、端口转发、终端、隐私屏、剪贴板、音频、多屏、录屏等。
- **Pro 控制面**（`pro/`，净室重写，与官方闭源 Pro 的 API 协议兼容）：原版客户端无需修改即可使用
  - 用户账户体系：登录/JWT/心跳/多设备绑定、2FA(TOTP)、禁用/启用
  - 地址簿：个人地址簿、标签/标签色、共享地址簿、peer 增删改
  - 设备管理：在线状态、归属用户、设备分组、别名/备注
  - 审计日志：API 审计 + 客户端上报的连接/文件传输审计、会话录像上传
  - OIDC 单点登录（授权码 + 设备轮询）、LDAP 登录
  - Web 控制台（21114 端口）：设备/用户/分组/地址簿/审计/设置/客户端部署
  - **官方 WebUI 兼容层**（v0.9）：把官方 1.8.8 控制台静态资源（官方发布包 `amd64/static/*`）
    拷进 `<data>/webui/` 即可**原样**运行官方 UmiJS 控制台——`/api/*` 官方控制面协议由自研
    兼容层提供（约 110 条路由），`/` 自动跳官方 UI，内置控制台保留在 `/console`
  - 自定义客户端生成：生成带预置服务器配置的安装包（导入配置 / 静默安装脚本）
  - 开放 API token（脚本化管理）

## 快速开始

```bash
# 1) 构建全部（需要 Rust 1.80+ ；客户端另需 Flutter，可用上游 build.py）
cd server && cargo build --release          # hbbs / hbbr / rustdesk-utils
cd ../pro && cargo build --release          # rustdesk-pro（控制面）
cd ../client && cargo build --release       # rustdesk 核心（Flutter 打包见 client/docs）

# 2) 或者 Docker 一键起完整服务端
cd deploy && docker compose up -d
#   hbbs 21115-21116(tcp/udp),21118  hbbr 21117,21119  pro(API+控制台) 21114
#   首次打开 http://<server>:21114  默认 admin / test1234
#   （可选）官方 WebUI：把官方 rustdesk-server-linux-amd64.tar.gz 的 amd64/static/* 解到
#   pro 的 <data>/webui/，/ 即变成官方控制台；内置控制台仍在 /console
```

客户端配置：ID 服务器=`<host>`，中继=`<host>`，Key=`hbbs 的 id_ed25519.pub`，
API 服务器（控制面）=`http://<host>:21114`（HTTPS 反代时填 https 地址）。

## 与官方 RustDesk Server Pro 的关系（含 1.8.8 实测分析）

官方 Pro 闭源收费：[rustdesk-server-pro](https://github.com/rustdesk/rustdesk-server-pro)
仓库只有安装脚本（install/update/uninstall + SLA），运行时装的是 Releases 里的预编译二进制
（本仓库分析对象：`rustdesk-server-linux-amd64` v1.8.8，2026-11-19）。在 PVE VM 上实测：

- hbbs-pro 单二进制内嵌 API（21114）+ 内置 UmiJS Web 控制台（`/static/`，27 个页面 chunk）
  + 地址簿模块（ab.rs）+ 团队（team.rs）；**无 license 也能启动并登录**（admin/test1234），
  但地址簿写操作等会返回 `{"error":"License is not set"}`。
- 启动日志暴露的服务端开关：`DEPLOYMENT_REQUIRED`（设备必须经 API 部署才能注册）、
  `ACCESS_REQUIRE_LOGIN`、`ONLY_ADMIN_ACCESS_UNASSIGNED`、`DISABLE_NEW_DEVICE`、
  `ID_CHANGE_SUPPORT`、`DISABLE_TCP_HTTP_PROXY`、`SYNC_DEVICE_NAME_WITH_HOSTNAME`、
  `ALLOW_NON_ADMIN_SEE_OTHER_GROUP`、`ONLY_ADMIN_ACCESS_LOGS`、`ENABLE_IP_BLOCKER`、
  `DISABLE_READ_ACCESSIBLE`、`NEW_USER_ENFORCE_TFA`、`AUDIT_RETENTION_DAYS`、
  `MAX_TCP_PER_MIN/MAX_UDP_PER_MIN`、`MAX_MESSAGE_KB=2112` 等。
- 控制台 JS 内 50+ 个管理接口，覆盖：地址簿(含回收站/规则/共享)、角色(admin-roles /
  control-roles)、审计(conn/file/alarm/console + 远程断开)、策略(strategies/assign/op)、
  设备/设备组/用户组、SMTP、LDAP、OIDC(settings/reorder/link)、Token、统一密钥对、
  自定义客户端版本管理、Team、Geo、会话过期、TFA(备用码/强制)、邀请、公告等。

本仓库 `pro/` 是净室独立实现（不包含官方任何代码/二进制），对照**客户端协议**逐条对齐，
并实现了上表的功能子集（详见 [pro/README.md](pro/README.md) 的“功能清单”对照表）：
登录/2FA(强制+备用码)/邮箱验证码/OIDC/LDAP/找回密码、多地址簿+共享授权+回收站+旧版兼容、
设备/设备组/用户分组/策略、心跳下发策略与远程断开、审计三件套+活动会话+控制台审计+仅管理员可见+保留清理、
部署/分配 API、用户会话管理、录像、API 令牌、客户端生成器（hbbs 公钥默认）、SMTP+邀请设密链接、
角色权限（管理员 scope 角色 / 控制角色 / 用户分组设备组授权）、geo 中继规则、站点公告、禁用可访问设备查询、
自定义客户端版本管理（preset-* 预置分配）、数据库备份、Web 控制台（12 页）、
官方 WebUI 兼容层（v0.9：托管官方 1.8.8 控制台静态包 + 官方 `/api/*` 协议，`/console` 为内置控制台）。
`server/` 的 hbbs 另有可选联动补丁（`PRO_API_URL`）：DEPLOYMENT_REQUIRED / DISABLE_NEW_DEVICE /
ACCESS_REQUIRE_LOGIN / ONLY_ADMIN_ACCESS_UNASSIGNED / ID_CHANGE_SUPPORT / 控制角色与用户分组授权 /
geo 中继选择在 hbbs 侧生效。
客户端接口契约由 `pro/tests/smoke_test.py` 185+ 断言端到端覆盖（含内置 SMTP sink 测邮件全流程）；
`tools/hbbs_gate_test.py` 用原始 protobuf 报文验证 hbbs 联动。

许可证：AGPL-3.0（同上游 client/server）。

## 端口与 WAF

完整的端口用途表与 WAF/反代接入建议见 **[docs/PORTS.md](docs/PORTS.md)**。
一句话：**只有 21114（HTTP API + 控制台）适合过 WAF/HTTPS 反代**；21115–21119 是二进制/UDP/中继大流量，
走防火墙 L4 直连（21116 的 UDP 必须映射）。

## 上游同步

```bash
scripts/sync-upstream.sh   # 拉取 rustdesk / rustdesk-server / hbb_common 最新 master 并覆盖对应目录
```
