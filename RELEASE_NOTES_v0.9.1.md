# v0.9.1 — 官方 WebUI 许可改为自有 license（后端校验）+ 版本号对齐官方 1.8.8

## 变更
- **许可校验（后端）**：官方 WebUI 的 LICENSE 从「任意非空字符串即有效」改为**后端校验**：
  - 默认许可证 `Rustdesk@dzy-lic!`（可用环境变量 `PRO_LICENSE` 覆盖）；只存在于后端，
    **Web 前端不硬编码**（官方控制台静态包不做任何改动）
  - 未设置 → 与官方未授权服务器一致（"License is not set" 红条 + Enter License 弹窗）
  - 匹配默认许可证 → 已授权 `Basic`（`{max_users:100, max_peers:1000, expiry:+365d}`，横幅/弹窗消失）
  - 其他任意值 → `license.status_text = "Your license is invalid."`（官方 locale 键，
    中文界面显示「许可证无效」）
- **版本号对齐官方**：`POST /api/initialState` 的 `version` 改为与托管的官方控制台同版 `1.8.8`
  （欢迎页显示「欢迎使用 RustDesk 1.8.8」，不再出现「新版本可用: 1.8.8」提示，避免版本指纹差异）
- 文档：pro/README 的许可/版本说明同步更新

## 验证
- API：未设置 → not set；错误值 → invalid；`Rustdesk@dzy-lic!` → Basic；`PRO_LICENSE` 覆盖生效；`version == "1.8.8"`
- 浏览器实测官方 WebUI：欢迎页显示 1.8.8、无升级提示；错误许可显示「许可证无效」；正确许可无横幅/弹窗
- `tests/smoke_test.py` 187 断言全过（debug+release）；`cargo build` 0 告警
- 版本 0.9.1；资产：rustdesk-pro-0.9.1-linux-amd64.tar.gz
