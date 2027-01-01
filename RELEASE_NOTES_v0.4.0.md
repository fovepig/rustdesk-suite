# v0.4.0 — 自定义客户端版本管理（preset 预置分配）+ 禁用可访问设备 + 数据库备份

## 新增
### 自定义客户端生成器升级
- **保存的客户端配置**（custom_clients 表，带版本号）：名称 / 服务器 / API / Key / **10 项 preset-\* 预置分配**
  （归属用户、策略、设备分组、设备备注、设备显示名/用户名、地址簿名/标签/别名/备注）
- 每次编辑版本 +1；「生成」一键产出 `RustDesk2.toml` + Windows PowerShell / Linux / macOS 配置脚本
- 生成的 toml 内嵌 `preset-*` 选项：客户端首次 `POST /api/sysinfo` 上报时自动完成用户/分组/地址簿绑定
  （sysinfo 的 preset 处理链路已有，本次联通并加入端到端测试）

### 访问控制
- **DISABLE_READ_ACCESSIBLE**：开启后 `/api/users`、`/api/peers`、`/api/device-group/accessible`
  返回 `Retrieving accessible devices is disabled.`（客户端契约：据此清空可访问设备面板）

### 运维
- **数据库备份**：设置页一键下载 pro.db（`VACUUM INTO` 一致性快照，含用户/设备/地址簿/审计/设置）

### 控制台
- 「客户端生成」页重做为配置列表（新建/编辑/生成/删除/版本号/预置徽标）；
- 设置页新增 备份卡片、DISABLE_READ_ACCESSIBLE 开关

## 测试
- `smoke_test.py` 155+ 断言全部通过（新增：disable_read_accessible 三接口、custom clients 创建/列表/render/更新版本+presets 替换/删除、preset sysinfo 自动分配、backup 返回 SQLite 快照+鉴权）

## 资产
- `rustdesk-pro-0.4.0-linux-amd64.tar.gz`
- `rustdesk-server-patched-0.4.0-linux-amd64.tar.gz`（与 v0.3 相同补丁，版本重打包）
