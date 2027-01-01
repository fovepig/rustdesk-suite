# v0.9.4 — 代码审查整改（P0/P1/P2）：兼容层授权收口 + 2FA 官方形状修正 + 若干加固

对 v0.9.x 全部改动（compat.rs 新增 ~2900 行、api_group/api_ab/db/main/util 修改）做了一轮代码审查，
以下为发现与整改。

## P0（越权）
- **compat 层授权缺失**：此前所有官方控制台端点只校验「已登录且拥有任意 scope 的操作员」(`op()`)，
  因此只有 devices 权限的角色也能建/改用户、把自己提成管理员、建 API 令牌、改设置、建/删角色、
  删设备、改任意地址簿等（提权/横向越权）。
  修复：新增 `op_scope(pool, headers, scope)`，按 `/admin/api/*` 同款 scope 逐端点收口——
  - users：user-list / user CRUD / enable-users / note / force-logout / tfa enforce /
    disable_login_verification / invite / reinvite
  - devices：peer update / enable-peers / devices delete / devices note
  - groups：groups list + 组 CRUD + user-groups/device-groups 成员
  - strategies / roles / settings（含 session exp、id-change、team/smtp/keypair/geo/exec/oidc-settings）/
    tokens / clientgen（custom-clients）/ addressbooks（AB 批量操作、回收站、共享 AB）
  - 自助类（initialState/cfg/names/本人会话/本人 2FA/头像等）保持任意操作员
- **审计端点**：在 `audits` scope 之外叠加 `only_admin_access_logs` 闸门（非管理员且开启该设置 → 403，
  与 `/api/audit*` 语义一致）

## P1（功能/安全）
- **2FA 官方控制台形状修正**（此前账号设置页「启用 2FA」不可用）：
  - `POST /api/user/tfa/totp/enable` 返回 **otpauth URL 纯字符串**（官方响应类型），
    Renew 2FA 流程带 `tfa_code` 时先校验当前码
  - `POST /api/user/tfa/totp/verify` 返回 `{success, backup_codes}`，启用成功即生成 8 个备用码
  - `POST /api/user/tfa/totp/verify-user`（未鉴权，强制 TFA 页）改按官方字段
    `name`/`tfa_code`，校验 pending secret（无则用已存 secret/备用码），成功激活并返回
    `{success, backup_codes}`；**补限速**：按用户 10 次失败/10 分钟（复用 `code-user:{uid}` 键），
    成功清零（此前可无限速暴力尝试 TOTP）
  - `initialState.user` 注入 `status_tfa`（2=已启用 / 0=未启用），驱动账号设置页状态显示
- **管理员护栏**：
  - `DELETE /api/user/{id}`：不能删除最后一名管理员（对齐 `/admin/api/users/{id}`）
  - `PUT /api/user`：不能把自己禁用、不能把最后一名管理员降级
  - `PUT /api/enable-users`：批量禁用时跳过自己
- **OIDC 设置 PUT**：`client_secret` 为 `"********"`（掩码回传）或空时保留原密钥（此前会把掩码写库
  导致 OIDC 登录失效）；尊重 `enabled` 字段

## P2（细节）
- `initialState.license` 仅管理员返回（官方 `license?: null when user is not admin`）
- `names`：`limit` clamp 1..1000、`offset` 非负
- 策略：重命名/改名为已存在的名字返回 `Strategy already exists`（此前静默失败）；
  `strategies/assign` 指定不存在的策略返回 `Strategy not found`（此前静默解除分配）
- 审查记录（未改，文档化）：`audit/disconnect` 仍为整设备断开（非单会话）、`keypair` 重置只改本地
  public_key 设置（不影响 hbbs 实际密钥）、`invite` 不真正发信、`tfa/disable` 不要求验证码、
  VIEW-only 官方权限位在本地 scope 模型下等价于该模块全权限（scope 无读写拆分）

## 验证
- 越权回归（API 实测）：devices-only 角色的操作员调 `/api/settings` PUT、`/api/user-list`、
  `POST /api/user`、`/api/tokens`、`/api/admin-roles` 全部 403；`GET /api/peers`（devices scope）正常；
  管理员全量端点仍正常
- 2FA：用临时实例对 admin 走通 enable(string) → verify(code) 返回 success+8 个备用码 →
  verify-user 错码 `{success:false}` 且第 11 次 429 → 正确码 `{success:true,...}`
- 护栏：自禁用/删最后管理员/降级最后管理员均被拒；OIDC 掩码 secret 回写后库内仍为原值
- `tests/smoke_test.py` 187 断言全过（debug+release）；`cargo build` 0 告警
- 版本 0.9.4；资产：rustdesk-pro-0.9.4-linux-amd64.tar.gz
