# v0.7.0 — 安全加固 + 性能优化 + 告警清零 + 端口/WAF 文档

## 安全修复（对照代码审查清单）
- **OIDC fail-closed**：JWKS 缺失/拉取失败/验签失败一律拒绝登录，不再回退“未验签 payload”
- **登录防爆破**：`/api/login` 按 (IP,用户名) 10 次/10 分钟、按 IP 50 次/10 分钟锁定（429）；
  TOTP/邮箱验证码每个 pending secret 5 次/10 分钟
- **录像配额**：`record_quota_mb`（默认 1024，0=不限），无鉴权 `/api/record` 超限返回 error
- **CORS 默认关闭**：原 `CorsLayer::permissive()` 移除；需要跨域时 `PRO_CORS_ORIGINS=https://a,https://b` 或 `*`
- 内部网关密钥常量时间比较；未配置 `internal_secret` 时启动告警
- `/api/devices/cli` 对已部署设备校验 uuid 冲突（ID_TAKEN）
- 审计 nonce 改为“处理成功后再落库”（失败可重试不丢事件）

## 功能补全（贴近官方 Pro）
- `ALLOW_NON_ADMIN_SEE_OTHER_GROUP`（allow_non_admin_see_other_group）
- hbbs `MAX_TCP_PER_MIN` / `MAX_UDP_PER_MIN`（按源 IP 每分钟限流，0/未设不限）
- 控制台操作审计覆盖扩充（device.update/delete、user.update、group.update、ab_profile.update）
- 登录防爆破/录像配额 设置项与控制台开关

## 性能优化
- 设置值短 TTL 缓存（write-through）、控制台角色 scope 缓存（变更即失效）
- 列表去 N+1：admin 设备/用户列表、可访问 peers/users、共享地址簿列表（批量 map / GROUP BY）
- GeoIP 国家查询移入 `spawn_blocking`（不阻塞 async 工作线程）
- hbbs `find_by_ip` 不再整体克隆 peer map（持锁 try_read 扫描）
- SQLite 迁移改用 `PRAGMA user_version` 标记，避免每次启动重复 ALTER

## 工程
- 编译告警清零：pro 9 条、server 9+2 条（含未用变量/死代码 `_unused` 桩/未用字段）全部清理；
  剩余仅 cargo 对上游依赖 `nom v5.1.2` 的 future-incompat 提示（第三方）
- 新增 **docs/PORTS.md**：端口用途表 + 哪些端口过 WAF 的建议
- smoke_test 165+ 断言全部通过（新增：登录锁定 429/用户隔离、2FA 5 次锁定、录像配额、
  allow_non_admin_see_other_group、cli ID_TAKEN、device.update 审计）；hbbs_gate_test 复跑通过
  另以 `MAX_UDP_PER_MIN=2` 实测 hbbs 限流生效（第 3 个报文被丢弃）

## 资产
- `rustdesk-pro-0.7.0-linux-amd64.tar.gz`
- `rustdesk-server-patched-0.7.0-linux-amd64.tar.gz`（含限流 + find_by_ip 优化 + 告警清理）
