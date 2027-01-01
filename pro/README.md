# rustdesk-pro — 开源自研的 RustDesk Server Pro 兼容控制面

官方 RustDesk Server Pro 闭源收费（[rustdesk-server-pro](https://github.com/rustdesk/rustdesk-server-pro)
仓库只有安装脚本和预编译二进制）。本目录是对照其**客户端公开协议**（以及 1.8.8 版二进制的
行为探测）独立实现的兼容控制面：**原版 OSS 客户端（1.3+/1.5.x）无需修改**，配置 API 服务器
指向本服务即可获得 Pro 的主要功能。

- 语言：Rust（axum 0.8 + sqlx/SQLite + reqwest + ldap3）
- 端口：`21114`（HTTP API + 内置 Web 控制台）
- 默认账号：`admin` / `test1234`（首次启动自动创建，请立即修改）
- 许可证：AGPL-3.0

```
pro/
├── src/
│   ├── main.rs        路由表 + 启动（--port/--host/--data 或 PRO_PORT/PRO_HOST/PRO_DATA_DIR）
│   ├── db.rs          SQLite schema（22 张表）与初始化
│   ├── model.rs       User / Device 模型与 wire payload
│   ├── auth.rs        Bearer 令牌、会话、admin 校验、API token
│   ├── api_auth.rs    /api/login(/login-options/currentUser/logout) + 2FA 二步 + OIDC 端点
│   ├── api_ab.rs      多地址簿（personal/shared/profiles/peers/tags）+ 旧版单地址簿兼容
│   ├── api_sync.rs    /api/sysinfo /api/heartbeat(策略下发+断开+刷新) /api/switch-grant /api/record
│   ├── api_audit.rs   /api/audit/{conn,file,alarm}（无鉴权上报+nonce 去重）+ 活动会话查询 + 备注
│   ├── api_group.rs   /api/users /api/peers /api/device-group/accessible（"可访问设备"面板）
│   ├── api_deploy.rs  /api/devices/deploy /api/devices/cli（API 令牌批量部署/分配）
│   ├── admin.rs       /admin/api/*（控制台后端：设备/用户/角色/分组/策略/地址簿/审计/记录/设置/OIDC/令牌/客户端生成/邀请）
│   ├── compat.rs      官方 WebUI 兼容层：/static/* 托管 data/webui + 官方控制台 /api/* 协议（initialState/user-list/groups/strategies/roles/ab/settings/...）
│   ├── internal.rs    /api/internal/hbbs/check — 给打过补丁的 hbbs 的访问控制网关（X-Pro-Secret）
│   ├── geoip.rs       GeoLite2-Country mmdb：下载/校验/缓存/国家查询（media: data/geoip/）
│   ├── ldap.rs        LDAP 登录（搜索+bind，自动建本地用户）
│   ├── oidc.rs        OIDC 授权码登录（discovery/JWKS 校验/id_token，设备轮询）
│   ├── smtp.rs        SMTP 邮件（邀请链接 / 测试）
│   ├── totp.rs        RFC 6238 TOTP（HMAC-SHA1，30s，6 位）
│   └── util.rs        JSON 提取、分页、ApiError
├── web/               内置 Web 控制台（纯 HTML/CSS/JS，include_str! 打进二进制；含公开 /invite 设密页）
├── tests/smoke_test.py  端到端冒烟测试（客户端契约 + 控制台 API + 角色/网关/邀请/备用码/用户分组/会话/内置 SMTP sink + 限速/配额，185+ 断言）
└── Cargo.toml
```

## 功能清单（对照官方 Pro 1.8.8 分析）

官方 Pro 的功能由 1.8.8 二进制启动日志、内置控制台（UmiJS，27 个页面）与 50+ 个
`/api/*` 管理接口得出。对照如下：

| 功能 | 官方 Pro | 本项目 | 说明 |
| --- | --- | --- | --- |
| 客户端账号登录（UserModel.login/currentUser/logout） | ✅ | ✅ | 不透明 Bearer 令牌、滑动 7 天过期、401 语义与客户端一致 |
| 登录防爆破 / 限速（ENABLE_IP_BLOCKER 等） | ✅ | ✅ | `/api/login` 按 (IP,用户名) 10 次/10 分钟、按 IP 50 次/10 分钟锁定（429）；2FA/邮箱验证码按 **user_id 跨 secret 累计** 10 次/10 分钟（重新登录换 secret 不会重置，同时计入 IP 计数） |
| 受信代理识别真实客户端 IP（TRUSTED_PROXY_CIDRS / IP_HEADER 等价） | ✅ | ✅ | `trusted_proxies`（默认 `local` = 回环/内网/链路本地/CGNAT）+ `ip_header`（默认 X-Real-IP→X-Forwarded-For，`none` 禁用）设置，与 hbbs 1.1.17 同模型；限速按真实客户端 IP（WAF 后不会全站共享一个 IP 额度） |
| 登录错误/禁用/未验证状态 | ✅ | ✅ | 400/401 + `{"error": ...}` |
| 2FA（TOTP）登录二步 | ✅ | ✅ | `email_check`/`tfa_check` 流程 + `secret` 二步校验 |
| 2FA 强制新用户（NEW_USER_ENFORCE_TFA） | ✅ | ✅ | 新用户自动生成 TOTP 并强制校验；OIDC 用户豁免 |
| 2FA 备用码（一次性恢复码） | ✅ | ✅ | 控制台生成 8 个备用码（哈希存储，登录二步可用，单次消费） |
| OIDC 单点登录（授权码+轮询） | ✅ | ✅ | `common-oidc` login-options、discovery（1h 缓存）、**JWKS 验签 fail-closed**（缺 jwks_uri/验签失败一律拒绝；JWKS 缓存 10 分钟、kid 未命中强制刷新；校验 aud/exp/iss）、自动建号 |
| LDAP 登录 | ✅ | ✅ | ldap:// 搜索+bind，登录时回退并自动建本地用户 |
| SMTP 配置 + 测试发信 | ✅ | ✅ | 设置页 SMTP（starttls/tls/none）+ 测试邮件 |
| 用户邀请（一次性设密链接 + 邮件） | ✅ | ✅ | 控制台「邀请」生成 7 天一次性链接；配 SMTP 可发信；公开 /invite 页面设密 |
| 邮箱验证码二次验证（EMAIL_TFA_ENABLED） | ✅ | ✅ | 未启 TOTP 的用户登录时发 6 位码邮件，二步 email_code 校验 |
| 找回密码（邮件一次性链接） | ✅ | ✅ | 登录页「忘记密码」→ /api/password/reset-request → /invite 设密页 |
| 地址簿：个人地址簿（多地址簿 API） | ✅ | ✅ | `/api/ab/personal` `/peers` `/tags/{guid}` 等全套 |
| 地址簿：标签/颜色/重命名/删除传播 | ✅ | ✅ | — |
| 地址簿：共享地址簿 + 授权（只读/读写/完全控制） | ✅ | ✅ | 控制台管理 profiles/grants/peers |
| 地址簿：旧版单地址簿兼容（老 Sciter 客户端） | ✅ | ✅ | `GET/POST /api/ab`、`POST /api/ab/get`（双重转义格式） |
| 地址簿：回收站（删除可恢复/清空） | ✅ | ✅ | 删除进 ab_bin；控制台回收站列表/恢复/清空 |
| 地址簿：访问规则 | ✅ | ❌ | 用共享授权/角色近似 |
| 设备管理（在线状态/主机名/系统/用户/备注） | ✅ | ✅ | 心跳 60s 在线窗口；sysinfo 上报 |
| 设备分组 | ✅ | ✅ | 控制台 CRUD + 分组绑定策略 |
| 用户分组（→ 设备组授权） | ✅ | ✅ | 成员 + 关联设备组 = 追加访问授权（hbbs 联动 punch 检查中生效） |
| 设备部署 `/api/devices/deploy`（API 令牌） | ✅ | ✅ | `OK/INVALID_INPUT/ID_TAKEN` |
| 设备分配 `--assign`（API 令牌 → cli 端点） | ✅ | ✅ | user/strategy/group/note/地址簿 preset 全部支持 |
| 策略（安全设置同步） | ✅ | ✅ | 心跳下发 `config_options`；设备→用户→分组优先级；`modified_at` 变更检测 |
| 策略分配界面 | ✅ | ✅ | 控制台策略编辑器（28 种常用选项） |
| 审计：连接/文件/告警 上报（无鉴权+nonce 去重） | ✅ | ✅ | 空响应 200、5 分钟去重、active 查询、备注更新 |
| 审计：控制台操作审计（ConsoleAudit） | ✅ | ✅ 基础 | 管理操作写 kind=console 审计（用户/角色/设置/策略等关键变更）+ 登录事件 |
| 审计：保留天数清理（AUDIT_RETENTION_DAYS） | ✅ | ✅ | `audit_retention_days` 设置 + 后台任务每 10 分钟清理 |
| 录像存储配额 | ✅ | ✅ | `record_quota_mb`（默认 1024，0=不限）；超限返回 error 让客户端停止上传（未鉴权接口的兜底） |
| 会话固定过期（SESSION_EXPIRE_SINCE_LOGIN） | ✅ | ✅ | `session_expire_hours`（0=滑动 7 天） |
| 远程断开活动会话（heartbeat disconnect 指令） | ✅ | ✅ | 控制台"断开连接"→ 下次心跳下发 |
| 会话录像上传 `/api/record` | ✅ | ✅ | new/part/tail/remove；控制台列表/下载/删除 |
| 服务器 API 令牌（Tokens） | ✅ | ✅ | 控制台生成 `rdpro_...`、哈希存储 |
| 自定义客户端生成器 + 版本管理 | ✅ | ✅ 等价实现 | 保存客户端配置（名称/服务器/Key/**preset-\* 预置分配**），每次编辑版本号 +1；一键生成 `RustDesk2.toml` + Win/mac/Linux 配置脚本（代替云构建签名安装包；预置分配在首次 sysinfo 上报时自动绑定用户/分组/地址簿） |
| 中继选择：CIDR 规则（`relay_rules`） | ✅ | ✅ | JSON 或每行 `CIDR relay` 批量粘贴；hbbs 打洞/RelayResponse 时按客户端 IP 覆盖中继（最高优先级） |
| GeoIP 中继（国家/地区→中继） | ✅ | ✅ | GeoLite2-Country mmdb：控制台「更新 GeoIP」从 GitHub（P3TERX/GeoLite.mmdb）自动拉取，支持独立下载代理设置（可选，仅用于该下载），也可上传本地 mmdb；`geo_rules` {"CN":"relay:21117","default":...}；与 CIDR 规则并存且 CIDR 优先 |
| 服务器公钥展示 / 生成器默认 Key | ✅ | ✅ 基础 | `hbbs_public_key` 设置；客户端生成器未填 Key 时默认使用 |
| 用户登录会话管理（列表/单删/全部下线） | ✅ | ✅ | 控制台用户页「会话」 |
| 角色权限（admin-roles / control-roles） | ✅ | ✅ 基础 | 管理员角色=控制台 scope 集（12 种，导航自动裁剪）；控制角色=设备组白名单（hbbs 联动执行）；主管理员=全权 |
| 访问控制开关（hbbs 联动） | ✅ | ✅ | DEPLOYMENT_REQUIRED / DISABLE_NEW_DEVICE / ACCESS_REQUIRE_LOGIN / ONLY_ADMIN_ACCESS_UNASSIGNED / ID_CHANGE_SUPPORT（见下节） |
| 团队/组织信息（team） | ✅ | ✅ 基础 | 团队名/联系方式/备注（设置页 + `/admin/api/team-info`，概览显示）；无多租户拆分 |
| 站点公告 | ✅ | ✅ | `notice` 设置，控制台概览顶部横幅 |
| 非管理员可查看其他分组（ALLOW_NON_ADMIN_SEE_OTHER_GROUP） | ✅ | ✅ | `allow_non_admin_see_other_group` 开关 |
| 审计日志仅管理员可见（ONLY_ADMIN_ACCESS_LOGS） | ✅ | ✅ | 开启后非管理员/非审计角色调审计列表接口 403 |
| 禁用「可访问设备」查询（DISABLE_READ_ACCESSIBLE） | ✅ | ✅ | 三个 accessible 接口返回 `Retrieving accessible devices is disabled.`（客户端自动清空列表） |
| 数据库备份 | ✅（文件级） | ✅ | 设置页「下载 pro.db 备份」：VACUUM INTO 一致性快照 |
| 自定义客户端版本管理 | ✅ | ❌ | — |
| Web 控制台 | ✅ 27 页 | ✅ 12 页 + 官方 WebUI | 可原样托管官方 1.8.8 控制台（`data/webui/`，见下节「官方 WebUI 兼容层」）；内置控制台固定保留在 `/console`（概览/设备/用户/角色/设备分组/用户分组/策略/共享地址簿/审计/会话记录/客户端生成/设置） |

> 真实客户端联调（2027-01-01 于 VM103）：官方 RustDesk **1.5.5 Linux 客户端** 配置
> `custom-rendezvous-server/api-server` 指向本栈后：RegisterPk（经 hbbs 联动网关）→ `/api/sysinfo`
> → `/api/heartbeat` 全链路通过，控制台设备页出现真实设备（在线、主机名、OS、版本）。
>
> 安全加固（v0.7）：登录/验证码失败限速、OIDC fail-closed、录像配额、CORS 默认关闭
> （`PRO_CORS_ORIGINS` 显式开启）、内部密钥常量时间比较+未配置启动告警、cli 部署 ID 冲突检查。
> 性能（v0.7）：设置/角色 scope 短 TTL 缓存、设备/用户/地址簿列表批量化去 N+1、geoip 查找移出
> async 线程、hbbs 打洞主控识别免全表克隆、hbbs 每分钟限流、SQLite `user_version` 迁移标记。
>
> 二轮审查整改（v0.8）：验证码限速改按 user_id 跨 secret 累计（堵住“重新登录换 secret 重置计数”）；
> 受信代理 `trusted_proxies`/`ip_header`（同 hbbs 模型）→ WAF 后按真实客户端 IP 限速；
> OIDC 增加 iss 校验、JWKS 10 分钟缓存（kid 未命中强制刷新）、discovery 1h TTL；
> geoip admin 端点文件 IO 移入 spawn_blocking；hbbs find_by_ip 写锁 peer 延迟补查；
> 仓库卫生：`.gitattributes` + 全仓 LF 统一、移除误提交的 `__pycache__/*.pyc`。
>
> 端口与 WAF 接入说明见 [docs/PORTS.md](../docs/PORTS.md)。
>
> 客户端契约完整度：`tests/smoke_test.py` 覆盖登录(+2FA)、currentUser、全部地址簿端点、
> sysinfo、heartbeat(+策略/断开)、audit 全套、可访问面板、deploy/cli、record、settings、
> OIDC、client-gen 与管理端鉴权，全部通过。

## 官方 WebUI 兼容层（v0.9）

把官方 RustDesk Server Pro 1.8.8 的 UmiJS Web 控制台**原样**跑在本服务上：官方静态资源闭源、
不进本仓库，部署时从官方发布包拷入 `<data>/webui/` 即可，其余全部由内置兼容层处理。

```bash
# 从官方 rustdesk-server-linux-amd64.tar.gz 里取出控制台静态资源（amd64/static/*）
mkdir -p data/webui
tar xzf rustdesk-server-linux-amd64.tar.gz --strip-components=2 -C data/webui amd64/static
./rustdesk-pro --data ./data --port 21114
# 打开 http://<host>:21114/  → 303 → /static/index.html （官方控制台）
```

- `GET /`：`<data>/webui/index.html` 存在 → 303 到 `/static/index.html`；否则回退内置控制台。
  **内置控制台固定保留在 `/console`**（`/invite` 设密页不变）。
- `GET /static/{*path}`：从 `<data>/webui/` 出文件（`..` 防护、常见 MIME）；`/avatar/{name}` 头像直出。
- 官方控制台协议由 `src/compat.rs` 提供（`/api/initialState`、`/api/user-list`、`/api/groups`、
  `/api/peers`、`/api/strategies`、`/api/admin-roles`、`/api/control-roles`、`/api/settings`、
  `/api/ab/*`、`/api/audits/*`、`/api/oidc/*`、`/api/tokens`、`/api/custom-clients` 等约 110 条路由）；
  登录/登出沿用 `/api/login`、`/api/logout`、`/api/currentUser`（同一 Bearer 契约）。
- 映射要点：
  - 数字 id 以字符串 guid 暴露；**用户组 guid = 1e9 + id**（`/api/delete-groups` 是纯 guid 数组，
    用它和设备组 id 区分，避免两表 id 冲突误删）。
  - 官方 `GroupType`：**0 = 用户组，1 = 设备组**；`admin_roles` 表单数组 ↔ `users.admin_role_id`
    （单角色，取首个）；`grp` = 用户分组名。
  - 设备行 `strategy_name` 为官方三段式 `"设备 / 用户 / 设备组"`（`-` 未设，整体 `-` = 默认策略），
    `strategy` = 生效策略 guid；`GET /api/strategies` 会自动补内置 `Default` 策略行。
  - 官方 settings 19 键：原值存 `off:{KEY}` 供 initialState 回显，同时映射内部设置
    （only_admin_access_logs、disable_new_device、deployment_required、access_require_login、
    session_expire_hours、audit_retention_days、site_name、relay_servers_list…）。
  - 许可（LICENSE）：**后端校验、前端不硬编码**。未设置时与官方未授权服务器一致（"License is not set"
    横幅/弹窗）；默认许可证为 `Rustdesk@dzy-lic!`（可用环境变量 `PRO_LICENSE` 覆盖），
    提交匹配即视为已授权 "Basic"（`{max_users:100, max_peers:1000, expiry:+365d}`），
    其他任意值 → `license.status_text = "Your license is invalid."`（官方 locale 键，中文界面"许可证无效"）。
  - `POST /api/initialState` 的 `version` 固定上报 `1.8.8`（与所托管官方控制台同版，
    不出现"新版本可用"提示与版本指纹差异）。
  - 版本更新检测指向本仓库：官方控制台欢迎页在浏览器直连
    `api.github.com/repos/rustdesk/rustdesk-server-pro/releases/latest`；`/static/*.js` 出站时
    把该仓库 slug 替换为 `fovepig/rustdesk-suite`（环境变量 `PRO_UPDATE_REPO` 可覆盖，
    格式 `owner/name`），更新提示与链接只指向本项目 releases；`data/webui/` 磁盘文件不改。
  - 去除官方站硬编码：`/static/*.js` 出站时删除页脚 `rustdesk.com` 链接项、把许可证/文档/
    云构建链接改到本项目仓库（releases / 仓库首页），兜底把残余 `rustdesk.com` 全部替换为
    `github.com/<repo>`（含 `web/` 子目录的 Web 客户端 JS）；磁盘文件不改。
  - 授权：兼容层端点按 `/admin/api/*` 同款 scope 校验（users / devices / groups / strategies /
    roles / audits / settings / tokens / clientgen / addressbooks）；审计端点叠加
    `only_admin_access_logs` 闸门；禁止自禁用、删除/降级最后一名管理员。
  - 2FA 流：`/api/user/tfa/totp/enable` 返回 otpauth URL 字符串，`/verify` 与 `/verify-user`
    返回 `{success, backup_codes}`；`initialState.user.status_tfa` 驱动账号设置页状态；
    `verify-user` 未鉴权但按用户限速（10 次/10 分钟）。
  - 官方 admin 角色 `permissions` 为 `module<<8|level` 数组，原样存取并换算成本控制台 scope
    （users/devices/groups/audits/strategies/clientgen/roles）；control 角色 `info:{proto:[..]}`
    原样回显、`status` 0/1 可启停。
- 局限：审计 CSV 导出、告警/审计部分列、自定义客户端真实打包（官方为云端签名构建）、
  OIDC 设置高级字段（部分透传）、地址簿跨组访问规则（近似处理）等仍为简化实现。

## hbbs 联动（访问控制强制开关）

本仓库 `server/` 的 hbbs 已打上可选网关补丁（`server/src/pro_gate.rs`）：设置环境变量
`PRO_API_URL=http://<pro>:21114`（+ `PRO_API_SECRET`，与 pro 的 `PRO_INTERNAL_SECRET` 或设置页
「内部网关密钥」一致）后，hbbs 在注册与打洞两个点向 pro 的 `/api/internal/hbbs/check` 咨询：

| pro 设置（控制台「设置→访问控制」） | 行为 |
| --- | --- |
| `deployment_required` | RegisterPk：未部署（devices.deployed=0）或未知设备 → `NOT_DEPLOYED`（客户端提示需 `--deploy`） |
| `disable_new_device` | 未知设备一律 `NOT_DEPLOYED`，必须先经 deploy/cli/分配 |
| `id_change_support` | 允许 RegisterPk.old_id→新 ID 迁移设备记录（控制台归属/分组随之迁移） |
| `access_require_login` | PunchHoleRequest：主控设备必须已在 pro 绑定账号，否则拒绝（other_failure 提示） |
| `only_admin_access_unassigned` | 目标设备未分配用户时，仅主控账号是主管理员才允许连接 |
| 控制角色 | 主控账号绑定控制角色且 `all_groups=false` 时，仅允许连接自己设备、角色白名单设备组、或用户分组授权的设备组内的设备 |
| `relay_rules`（CIDR）/ `geo_rules`（GeoIP） | PunchHole/RelayResponse 时按客户端 IP 覆盖中继：先 CIDR 规则，未命中再查 GeoIP 库得到国家 ISO 码映射 `geo_rules`（可配 `default`），未命中回退 hbbs 默认 |
| `MAX_TCP_PER_MIN` / `MAX_UDP_PER_MIN` | hbbs 按来源 IP 每分钟限流（env 设置，0/未设 = 不限），超限丢弃连接/报文 |

审计侧：`only_admin_access_logs` 开启后非管理员账号请求 `/api/audit/*` 列表返回 403。

未设置 `PRO_API_URL` 时 hbbs 行为与上游完全一致（fail-open：pro 不可达时放行并记日志）。
`tools/hbbs_gate_test.py` 用原始 protobuf UDP 报文对打过补丁的 hbbs 做端到端验证。

## 运行

```bash
cargo build --release
./target/release/rustdesk-pro --data ./data --port 21114
# 浏览器打开 http://<host>:21114  →  admin / test1234
# 若 <data>/webui/ 放入了官方控制台静态资源，/ 自动跳官方 WebUI；内置控制台始终在 /console
```

Docker 一键部署见 `deploy/docker-compose.yml`（`docker compose up -d --build`）。国内网络可传
`--build-arg`：`CARGO_MIRROR=rsproxy.cn`（cargo 稀疏索引镜像）与 `APT_MIRROR=mirrors.tuna.tsinghua.edu.cn`
（compose 变量同名）。已在 VM103 实测：镜像构建成功、compose 起 hbbs+hbbr+pro 后整套
`smoke_test.py` 在容器化栈上全部通过（`SMOKE_SMTP_HOST=<宿主机IP>` 让容器内 pro 能连到测试用 SMTP sink）。

环境变量：`PRO_PORT`（默认 21114）、`PRO_HOST`（默认 0.0.0.0）、`PRO_DATA_DIR`（默认 `data/`，
内含 `pro.db`、`records/` 录像目录；写入官方控制台到 `data/webui/` 即启用官方 WebUI 兼容层）。

配合 OSS 服务端：`server/` 的 hbbs（21115-21116/21118）与 hbbr（21117/21119）照常部署
（见 `deploy/`）。客户端填：
- ID 服务器 / 中继：`hbbs 主机`
- Key：`hbbs` 生成的 `id_ed25519.pub`
- API 服务器：`http://<host>:21114`（或 HTTPS 反代地址；`.114` 的推导规则见客户端文档）

客户端主机进程启动后会自动 `POST /api/sysinfo`（返回 `SYSINFO_UPDATED` → 客户端进入 Pro
模式）并每 3–15 s 心跳。

## 客户端 API 契约要点（实现依据）

- 动作类端点（peer/tag 增删改）成功 = **HTTP 200 且 body 严格为空**；错误 = `{"error": "..."}`
- `POST /api/sysinfo` 成功 = 纯文本 `SYSINFO_UPDATED`（否则客户端 is_pro 不开）
- `/api/audit/*` 上报无 Authorization，nonce 5 分钟内去重；`GET /api/audit/conn/active` 返回
  JSON **字符串**（guid）或 `null`
- 列表端点统一 `{"total": n, "data": [...]}`，分页 `current`(1 起) / `pageSize`
- 401 会让客户端清本地会话；错误文案为客户端翻译 key（"User not exist"、"Wrong password" 等）
- `GET /api/login-options` 返回 `["common-oidc/<json>"]`（官方 1.8.8 实测一致的格式）

## 测试

```bash
# 起服务后：
python3 tests/smoke_test.py http://127.0.0.1:21114
```
