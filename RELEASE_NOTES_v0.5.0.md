# v0.5.0 — 团队/组织信息 + Docker 全栈实测 + 真实客户端联调

## 新增/完善
- **团队/组织信息**（Team 等价）：设置页团队名/联系方式/备注，`GET /admin/api/team-info`，概览页显示团队信息
- **中继规则 CSV 批量导入**：relay_rules 输入框支持 JSON 数组或每行 `CIDR relay` 粘贴
- **Docker 交付实测通过**：Dockerfile 增加 `CARGO_MIRROR` / `APT_MIRROR` 构建参数；
  VM103 实际 `docker compose build`（rust:1.93 = Debian trixie，运行镜像已对齐 trixie-slim）并 `up -d`，
  在容器化 hbbs+hbbr+pro 栈上整套 `smoke_test.py` 155+ 断言**全部通过**（SMOKE_SMTP_HOST 支持容器外 SMTP sink）
- **真实客户端端到端验证**：官方 RustDesk 1.5.5 Linux 客户端（deb）配置 `custom-rendezvous-server=127.0.0.1`
  与 `api-server=http://127.0.0.1:21114` 后：RegisterPk（经 hbbs pro_gate 联动）→ sysinfo（is_pro）→
  heartbeat 全链路成功，控制台设备页出现真实设备：在线、主机名 ubuntu-gpu、OS、版本 1.5.5
- `.dockerignore` 排除 target/.git 等，避免 docker 上下文过大
- smoke_test 新增 team-info/overview 断言（155+），SMTP sink 监听 0.0.0.0 + `SMOKE_SMTP_HOST` 环境变量

## 资产
- `rustdesk-pro-0.5.0-linux-amd64.tar.gz`
- `rustdesk-server-patched-0.5.0-linux-amd64.tar.gz`（与 v0.4 相同补丁重打包）
