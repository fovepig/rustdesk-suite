# v0.9.3 — 官方 WebUI 中硬编码的 rustdesk.com 全部移除

## 变更
- `/static/*.js` 出站时（`compat::static_asset` → `rewrite_ui_bundle`）对官方控制台/Web 客户端
  的 JS 包做重写，**`data/webui/` 磁盘上的官方静态文件保持原样不改**：
  - 页脚 `rustdesk.com` 链接项（`{key:"RustDesk",title:"rustdesk.com",href:"https://rustdesk.com",...}`）
    **整项删除**（github 图标链接保留）
  - 许可证文档链接（「续费 / 升级许可证」按钮、许可证到期提醒文案里的
    `rustdesk.com/docs/en/self-host/rustdesk-server-pro/license/...`）→ 本仓库 releases 页
  - 高级设置「文档」链接（`rustdesk.com/docs/en/self-host/client-configuration/advanced-settings/`）
    → 本仓库首页；定制客户端云构建任务链接（`rustdesk.com/build/tasks/`）→ 本仓库 releases
  - 兜底：任何残余 `rustdesk.com` 字符串（含 `web/` 子目录 Web 客户端的
    `main.dart.js`、`web/js/dist/index.js`）统一替换为 `github.com/<repo>`
    （repo 同 `PRO_UPDATE_REPO`，默认 `fovepig/rustdesk-suite`）
- 文档：pro/README 同步说明

## 验证
- 出站 JS 实测：`umi.7c37df0a.js`、`web/main.dart.js`、`web/js/dist/index.js` 中 `rustdesk.com`
  出现次数均为 0；磁盘文件仍为官方原样；页脚项已删除、两处链接已指向 `github.com/fovepig/rustdesk-suite`
- 浏览器实测官方 WebUI：页脚不再出现 rustdesk.com、无 4xx/JS 报错，欢迎页/设备/用户等页面正常
- `tests/smoke_test.py` 187 断言全过（debug+release）；`cargo build` 0 告警
- 版本 0.9.3；资产：rustdesk-pro-0.9.3-linux-amd64.tar.gz
