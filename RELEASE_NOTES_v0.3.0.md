# v0.3.0 — 用户分组授权 + 会话管理 + 邮件验证码/找回密码 + 回收站 + geo 中继

## 新增
### 权限与访问控制
- **用户分组**：成员 + 关联设备组 = 追加访问授权（控制台新「用户分组」页）；
  hbbs 联动 punch 检查中生效，可穿透控制角色白名单拒绝
- **用户会话管理**：用户页「会话」→ 列表 / 单个下线 / 全部下线（FORCE LOGOUT）
- **审计日志仅管理员可查**（ONLY_ADMIN_ACCESS_LOGS）：非管理员/非审计角色请求审计列表 403
- **geo 中继规则**：设置 relay_rules（CIDR→relay 首匹配），hbbs 打洞/RelayResponse 时按客户端 IP 覆盖中继
  （hbbss 补丁新增 pro_gate::choose_relay + 两处钩子）

### 账号与邮件
- **邮箱验证码二次验证**（EMAIL_TFA_ENABLED）：未启 TOTP 的用户登录时向邮箱发送 6 位验证码（email_check 流程）
- **找回密码**：登录页「忘记密码？」→ POST /api/password/reset-request → 邮件一次性链接 → /invite 设密
- 站点公告（控制台概览横幅）、hbbs 公钥设置（客户端生成器默认 Key）

### 地址簿
- **回收站**：删除的联系人进入 ab_bin；控制台共享地址簿「回收站」列表 / 恢复 / 清空

## 测试
- `pro/tests/smoke_test.py` 140+ 断言全部通过（新增：用户分组授权/撤销、会话列表/单删/全下、
  内置 SMTP sink 实测测试邮件/邮箱验证码/重置邮件全流程、回收站恢复/清空、仅管理员审计、
  geo 中继 CIDR 匹配、hbbs 公钥默认）
- `tools/hbbs_gate_test.py` 复跑通过

## 资产
- `rustdesk-pro-0.3.0-linux-amd64.tar.gz`（版本号自本版起 0.3.0）
- `rustdesk-server-patched-0.3.0-linux-amd64.tar.gz`（hbbs/hbbr/rustdesk-utils，含 choose_relay 钩子）
