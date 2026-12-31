# v0.2.0 — hbbs 访问控制联动 + 角色 + SMTP/邀请 + TFA 备用码

## 新增
### hbbs ↔ pro 联动（server/ 补丁 `pro_gate.rs`）
设置 `PRO_API_URL=http://<pro>:21114`（可选 `PRO_API_SECRET`）后，hbbs 在注册/打洞时向 pro 校验：
- **DEPLOYMENT_REQUIRED**：未部署/未知设备注册返回 `NOT_DEPLOYED`（需 `--deploy`）
- **DISABLE_NEW_DEVICE**：未知设备必须经 API 部署/分配后才能注册
- **ID_CHANGE_SUPPORT**：RegisterPk.old_id → 新 ID 的设备记录迁移
- **ACCESS_REQUIRE_LOGIN**：主控设备必须已登录账号才允许打洞连接
- **ONLY_ADMIN_ACCESS_UNASSIGNED**：未分配用户的设备仅主管理员可连
- **控制角色分组白名单**：账号绑定控制角色后仅可连接自有设备 + 白名单设备组
未配置 PRO_API_URL 时行为与上游完全一致（pro 不可达时 fail-open）。

### 控制台 / 权限
- **角色页**：管理员角色（12 种控制台 scope，按角色裁剪导航与接口鉴权）+ 控制角色（设备组白名单）
- 用户页：角色绑定、**邀请**（7 天一次性设密链接，可发邮件）、**2FA 备用码**（8 个一次性恢复码）
- 设置页：访问控制开关、SMTP（starttls/tls/none + 测试发信）、登录会话有效期、
  审计保留天数、内部网关密钥
- 审计页：新增「控制台」分类（管理操作 kind=console 审计）
- 后端：`audit_retention_days` 后台清理；`session_expire_hours` 固定过期；`new_user_enforce_tfa`
  新用户自动生成 TOTP 并强制校验；`/api/internal/hbbs/check` 内部网关；公开 `/invite` 设密页

## 测试
- `pro/tests/smoke_test.py` 110+ 断言全部通过（debug + release 二进制）
- `tools/hbbs_gate_test.py`：手写 protobuf UDP 直测 hbbs 联动（默认 OK → NOT_DEPLOYED → deploy 后 OK）

## 资产
- `rustdesk-pro-0.2.0-linux-amd64.tar.gz` — 控制面二进制（默认 admin/test1234）
- `rustdesk-server-patched-0.2.0-linux-amd64.tar.gz` — 带 pro_gate 补丁的 hbbs/hbbr/rustdesk-utils

## 升级注意
- 本仓库 `server/libs/hbb_common` 已改为 rustdesk-server 的 submodule 锁定版本（69cea8da），
  保证 `cargo build --locked` 通过；`scripts/sync-upstream.sh` 会按各自 pin 拉取 hbb_common。
