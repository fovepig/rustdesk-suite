# v0.1.0 — rustdesk-suite：客户端 + 服务端 + 自研 Pro 控制面（首发）

## 仓库结构（monorepo，布局类似 CrossDesk）
- `client/` — RustDesk 客户端源码快照 v1.5.5（Rust 核心 + Flutter UI + scrap）
- `server/` — 开源服务端 hbbs/hbbr/rustdesk-utils v1.1.17（hbb_common 已 vendor）
- `pro/` — **自研开源的 Pro 兼容控制面**（Rust/axum + SQLite + 内置 Web 控制台，端口 21114）
- `deploy/` — Dockerfile + docker-compose（hbbs + hbbr + pro 一键部署）

## Pro 控制面功能（对照官方 1.8.8 实测分析，详见 pro/README.md）
- 客户端账号：登录 / 2FA(TOTP) / currentUser / logout / 不透明 Bearer 令牌
- 地址簿：个人地址簿、共享地址簿+授权（只读/读写/完全控制）、标签全生命周期、旧版单地址簿兼容
- 设备：sysinfo 上报、在线状态、归属用户、设备分组、备注、强制刷新、远程断开活动会话
- 策略：心跳下发 config_options（设备→用户→分组优先级）、modified_at 变更检测
- 审计：conn/file/alarm 三件套上报（无鉴权+nonce 去重）、活动会话查询、备注更新
- 部署/分配：API 令牌 + /api/devices/deploy + /api/devices/cli（--deploy / --assign）
- 会话录像上传（new/part/tail/remove）与控制台播放下载
- OIDC 单点登录（授权码 + 设备轮询，common-oidc login-options）+ LDAP 登录
- Web 控制台 10 页：概览/设备/用户/分组/策略/共享地址簿/审计/录像/客户端生成/设置
- 自定义客户端生成器（RustDesk2.toml + Win/mac/Linux 一键配置脚本）
- 测试：pro/tests/smoke_test.py 70+ 断言端到端契约测试，全部通过

## 资产
- `rustdesk-pro-0.1.0-linux-amd64.tar.gz` — 控制面 Linux x86_64 静态单文件二进制
  （运行：`./rustdesk-pro --data ./data --port 21114`，默认 admin/test1234）

> 官方 RustDesk Server Pro 为闭源收费软件；本仓库为独立净室实现，不包含其任何代码或二进制。AGPL-3.0。
