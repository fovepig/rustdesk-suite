# v0.8.0 — 二轮审查整改：2FA 限流修复 + 受信代理真实 IP + OIDC 加固 + 仓库卫生

## P0（事故级）
- **R1：验证码限速可绕过已修复** —— TOTP/邮箱验证码失败改为按 `user_id` 跨 secret 累计
  （10 次/10 分钟，成功清零），并计入 `login-ip` 计数：重新登录拿到新 secret 不再重置额度
- **R2：WAF/反代后限速 DoS 已修复** —— 新增 `trusted_proxies`（默认 `local`）与 `ip_header`
  设置（与 hbbs 1.1.17 `TRUSTED_PROXY_CIDRS/IP_HEADER` 同模型）：仅当 TCP 对端属于受信代理时
  采信 `X-Real-IP`/`X-Forwarded-For`（取最右侧非受信地址），限速按真实客户端 IP 独立计数；
  未受信来源伪造该头被忽略。控制台「基础设置」新增两个输入框；docs/PORTS.md 增补配置说明

## P1（仓库卫生）
- 移除误提交的 `tools/__pycache__/*.pyc`，`.gitignore` 增加 `__pycache__/`、`*.pyc`
- 新增 `.gitattributes`（`* text=auto` + 常见文本后缀 `eol=lf`），全仓统一 LF（清掉 18 个 CRLF 文件）

## P2（低危项）
- OIDC：校验 `iss`；discovery 缓存加 1h TTL；JWKS 缓存 10 分钟（kid 未命中强制刷新一次）
- `geoip/status`、`geoip/upload`、下载落盘的文件 IO 移入 `spawn_blocking`
- hbbs `find_by_ip`：写锁中的 peer 收集后在释放 map 锁之后再读（消除极端并发下取不到主控 id 的误拒）
- `ldap.rs` 去除冗余 `#[allow(dead_code)]`；文档：MAX_TCP/UDP 计数按源 IP 跨监听共享的说明

## 验证
- smoke_test 187 个断言全部通过（新增：验证码 per-user 锁定 + 换 secret 仍锁定（R1 回归测试）、
  未受信 X-Real-IP 忽略、受信 X-Real-IP 按真实 IP 独立锁定、X-Forwarded-For 取最右非受信地址、
  新设置项暴露）；hbbs gate 复跑通过；pro/server 编译 0 告警
- 版本 0.8.0；资产：rustdesk-pro-0.8.0-linux-amd64.tar.gz + rustdesk-server-patched-0.8.0-linux-amd64.tar.gz
