# v0.9.0 — 官方 WebUI 兼容层：原样托管官方控制台 + 官方 `/api/*` 控制面协议

目标：让官方 RustDesk Server Pro（1.8.8）的 UmiJS Web 控制台**原样**跑在本控制面上
（"和官方 Pro 一模一样"）。官方静态资源闭源、不入库：部署时把官方发布包里的
`amd64/static/*` 拷进 `<data>/webui/` 即可，`/` 自动切到官方控制台。

## P0（官方 WebUI 能登录、能看列表）
- **静态托管**：`GET /` → 若 `<data>/webui/index.html` 存在则 303 到 `/static/index.html`，
  否则回退内置控制台（内置控制台固定保留在 `/console`）；`/static/{*path}` 从 `data/webui/`
  出文件（`..` 防护 + 常见 MIME）；`/favicon.ico` 204；`/avatar/{name}` 头像直出
- **启动**：`main()` 设置 `webui_dir = <data>/webui`；`util::webui_dir()` OnceLock
- **`POST /api/initialState`**：官方全量引导（version/user/team/group/license/settings），
  settings 为官方 19 个键；另有 `GET /api/cfg`、`/api/user/info`、`/api/used_count`、`/api/names`、
  `/api/check/read`、`/api/session/exp_time`(GET/PUT)、`/api/id-change-support`(GET/PUT)
- **许可**：与官方未授权服务器一致——`LICENSE` 为空时返回 `license.status_text = "License is not set"`
  （红条横幅 + "Enter License" 弹窗）；在弹窗 / 设置→证书 里提交任意非空字符串即视为已授权
  "Basic"（`{type, max_users:100, max_peers:1000, expiry: +365d}`，横幅/弹窗消失，欢迎页显示用量）
- **设备列表 `GET /api/peers`**（官方控制台字段）：id/guid/info/status/user/user_name/
  device_group_name/note/device_name/device_username/os/version/ip/last_online/is_online/
  created_at/strategy/strategy_name/user_strategy_name/device_group_strategy_name/disabled/
  same_server；`strategy_name` 为官方三段式 `"设备 / 用户 / 设备组"`（`-` = 该级未设，整体 `-` =
  默认策略），`strategy` = 生效策略 guid；13 个模糊过滤键（`%..%`）+ 内存分页；保留原有权限门
- **用户列表 `GET /api/user-list`**：guid/name/display_name/email/note/status/is_admin/
  group_name/group_names/strategy(+strategy_name)/admin_role_name/admin_roles/control_role_name/
  third_auth_type，模糊过滤 + 分页；`POST /api/user`、`PUT /api/user`、`DELETE /api/user/{id}`——
  官方编辑表单的 `grp`（改分组）、`admin_roles`（角色名数组）、`control_role_name`、
  `strategy_name` 等全部兼容
- **群组**：`GET /api/groups?type=0|1`——按官方枚举 **0=用户组、1=设备组**（此前假设相反，已修正）；
  `POST/PUT /api/group`、`PUT /api/delete-groups`（批量删除数组无 type：用户组 guid 加 1e9 偏移
  与设备组数字 id 区分，避免两张表 id 冲突误删）、`GET/POST /api/user-groups/{guid}`、
  `GET/POST /api/device-groups/{guid}`、`DELETE /api/device-groups/{guid}/devices`
- **设备编辑**：`PUT /api/peer`（备注/设备名/用户名/所属用户/分组/策略名）、`PUT /api/enable-peers`、
  `DELETE /api/devices`（批量）/`DELETE /api/devices/{guid}`、`PUT /api/devices/note`

## P1（策略 / 角色 / 设置 / 令牌 / 地址簿 / 审计等页面全部可用）
- **策略**：`GET /api/strategies`（自动确保内置 `Default` 行；带 `status`/`peer_count`）、
  `GET/PUT /api/strategy`（PUT 的 guid 走 query，body 为 `{config_options, extra}` 对象；
  也兼容旧 `{options:"..."}`）、`PUT /api/strategy/status?guid=`（body 为 bool，也接受
  `{enable|status}`）、`PUT /api/strategy/op`（action=new/rename/duplicate/delete，
  duplicate 用 `name` 作新名字）、`POST /api/strategies/assign`（`{strategy?, peers?, users?, groups?}`，
  省略 strategy = 解除策略分配）、`GET /api/strategy/options`（27 键 JSON 字符串）；
  `db.rs` migration v2：`strategies.enabled`
- **角色**：`/api/admin-roles`（GET/POST/PUT/DELETE、`{guid}/users` 增减）；
  官方 `permissions` 为权限引用数组（`module<<8|level`），原样存取并在列表/详情回显，
  同时映射为内部控制台 scope（users/devices/groups/audits/strategies/clientgen/roles），
  被分配角色的操作员在官方 UI 里权限可真实生效；`type/user_groups/device_groups/unassigned` 透传。
  控制角色 `/api/control-roles`（GET/POST/PUT/DELETE、`/enable` 批量启停 status 0/1、
  用户增减）：`info:{proto:[..]}` 原样回显
- **设置**：`PUT /api/settings`（官方 19 键平铺字符串）——原值存 `off:{KEY}` 供 initialState 回显，
  并映射内部设置：only_admin_access_logs / disable_new_device / deployment_required /
  access_require_login / only_admin_access_unassigned / allow_non_admin_see_other_group /
  disable_read_accessible / new_user_enforce_tfa / id_change_support / audit_retention_days /
  TFA_ISSUER↔site_name / SESSION_EXPIRE_SINCE_LOGIN↔session_expire_hours / RELAY_SERVERS /
  ALWAYS_USE_RELAY
- **团队 / SMTP / 密钥 / GeoIP / execute**：`GET/PUT /api/team/info`（round-trip 存储，
  SMTP 块镜像到内部 smtp 设置并保留已存密码）、`POST /api/smtp/validate`、
  `GET/POST/PUT /api/keypair`、`GET/PUT/DELETE /api/geo`、`GET /api/geofile`、`POST /api/execute`
- **用户安全**：TOTP `/api/user/tfa/totp/{enable,verify,verify-user,backup-codes,disable,enforce}`、
  `disable_login_verification`、`/api/user/verification-code`、`/api/user/update-verify`、
  `/api/verify/{user,update}`、`unsubscribe-email`、`reset-password`、
  `POST/DELETE /api/user/avatar`、会话 `GET /api/user/sessions`、`PUT /api/user/delete-session`、
  `POST /api/user/force-logout`
- **令牌 / OIDC / 邀请 / 定制客户端**：`/api/tokens`（GET/POST + `{id}` DELETE）、
  `/api/oidc/settings`（GET/PUT/reorder/DELETE {name}）、`/api/oidc/login-options`、`/api/oidc/link`、
  `POST /api/invite`、`POST /api/reinvite`、`/api/custom-clients`（GET/POST、version、GET/PATCH/DELETE
  `{guid}`、POST `{guid}/{action}`）
- **地址簿**：`GET/DELETE /api/ab/rules`、`POST/PATCH /api/ab/rule`、`PUT /api/ab/password`、
  `/api/ab/peers/note`、`/api/ab/peers/tag`、`DELETE /api/ab/peer/guid/{ab}`、
  回收站 `/api/ab/bin/{restore,empty,guid,}/...`、共享 `/api/ab/shared/add`、
  `/api/ab/shared/update/profile`、`GET /api/ab/shared/profile/{ab}`、`DELETE /api/ab/shared`；
  补齐 `GET /api/ab/personal`、`GET /api/ab/peers`、`GET /api/ab/tags/{guid}` 等方法（与原客户端 API
  共用 handler）；`/api/ab/peers` 支持官方表格 5 个模糊过滤键并补充 `device_name`/`device_username`
  字段；`POST /api/ab/peer/add/{ab}` 支持官方"从设备列表导入"（只传 id 时自动从 devices 表
  补全用户名/主机名/平台）
- **审计页**：`GET /api/audits/conn|file|alarm|console` 直接映射内部 audits 表为官方列，
  `POST /api/audit/disconnect`

## P2（细节对齐 / 部署说明）
- 官方 WebUI 静态资源**不入库**（`.gitignore` 已覆盖 `pro/data/`、`deploy/data/`，另加 `/data/`）；
  部署时：`mkdir -p <data>/webui && tar xzf rustdesk-server-linux-amd64.tar.gz --strip-components=2 -C <data>/webui amd64/static`
- `data/webui/` 缺失时行为与 v0.8 相同（`/` 即内置控制台）；内置控制台改到 `/console`
- 文档：pro/README 增补「官方 WebUI 兼容层」章节（部署 / 字段映射 / 局限）

## 验证（VM103，2027-01-01）
- 官方 1.8.8 静态包放入 `<data>/webui/` 后浏览器实测：`/` 303 → `/static/index.html` →
  admin/test1234 登录 → 侧边栏全部页面（欢迎、设备、安全审计×4、用户、群组×2、角色×2、地址簿、
  策略、定制客户端、设置×8）渲染正常、无 4xx；注入 2 用户/2 设备/2 群组/2 策略后列表/详情数据正确；
  License 弹窗/横幅行为与官方未授权一致，提交任意字符串后转为已授权
- 官方形状写入流程 API 实测：建/改 admin 角色（权限数组→scope）、建/停用/改 control 角色、
  改用户（`grp`/`admin_roles`）、策略 new/assign/update（config_options/extra）、
  地址簿导入（自动补全设备信息）、改设备备注/策略 —— 全部 200 且读回一致
- `tests/smoke_test.py` 187 断言全过（原有客户端契约零回归）；pro `cargo build` 0 告警
- 版本 0.9.0；资产：rustdesk-pro-0.9.0-linux-amd64.tar.gz（server 未改动，沿用 0.8 资产）
