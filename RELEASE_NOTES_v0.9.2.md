# v0.9.2 — 官方 WebUI「新版本可用」检测改为本仓库

## 变更
- 官方控制台欢迎页会从管理员浏览器直连
  `https://api.github.com/repos/rustdesk/rustdesk-server-pro/releases/latest` 做版本更新检测
  （并根据结果展示「新版本可用: x.y.z」+ 指向官方仓库的链接）。
- 现在 `/static/*.js`（`compat::static_asset`）出站时把仓库 slug
  `rustdesk/rustdesk-server-pro/releases/latest` 替换为 `fovepig/rustdesk-suite/releases/latest`，
  更新检测与链接只指向本项目 releases；`data/webui/` 磁盘上的官方静态文件保持原样不改。
- 仓库可配：环境变量 `PRO_UPDATE_REPO`（`owner/name`，默认 `fovepig/rustdesk-suite`）。
- 与 v0.9.1 的 `version=1.8.8` 叠加后的效果：拉取本仓库最新 tag（如 `v0.9.2`）低于 1.8.8，
  不再出现「新版本可用: 1.8.8」提示；将来本仓库版本号高于所报版本时会正常提示。
- 文档：pro/README 增补「版本更新检测指向本仓库」说明

## 验证
- 实测 `/static/umi.7c37df0a.js` 经后端出站后含 `fovepig/rustdesk-suite/releases/latest`
  （2 处：api.github.com 探测 + github.com 链接），不再含 `rustdesk-server-pro` slug；
  磁盘文件未改
- 浏览器实测官方 WebUI 欢迎页：「欢迎使用 RustDesk 1.8.8」，无「新版本可用」提示；
  网络面板中更新检测请求指向 `api.github.com/repos/fovepig/rustdesk-suite/releases/latest`
- `tests/smoke_test.py` 187 断言全过（debug+release）；`cargo build` 0 告警
- 版本 0.9.2；资产：rustdesk-pro-0.9.2-linux-amd64.tar.gz
