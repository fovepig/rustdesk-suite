# rustdesk-suite 端口清单与 WAF 接入建议

> 适用：`deploy/docker-compose.yml` 默认拓扑（hbbs + hbbr + rustdesk-pro，同一主机/内网）。
> 结论先行：**只有 21114 是 HTTP，可以/应该过 WAF（推荐 443 HTTPS 反代）；21115–21119 是二进制
> 协议与 UDP/长连接大流量，WAF 无法解析，必须 L4 直连端口映射。**

## 1. 对外端口总表

| 端口 | 协议 | 组件 | 用途 | 需要公网 | 过 WAF | 说明 |
|---|---|---|---|---|---|---|
| **21114** | TCP (HTTP) | rustdesk-pro | 客户端 REST API（`/api/*`：登录/地址簿/sysinfo/heartbeat/audit/record/deploy/OIDC…）+ 内置 Web 控制台（`/`、`/assets/*`、`/admin/api/*`、公开 `/invite` 设密页）+ 内部网关 `/api/internal/hbbs/check`（hbbs 调用，X-Pro-Secret） | 是 | ✅ **推荐** | 唯一 HTTP 面。WAF 终结 TLS（443 → 21114）。见 §2 注意事项 |
| 21115 | TCP | hbbs | NAT 类型测试（`PORT-1`）；同时是本机回环控制台端口（仅 127.0.0.1） | 是（客户端 NAT 探测） | ❌ | 二进制协议（protobuf 帧），WAF 无法解析；直连映射 |
| **21116** | **TCP + UDP** | hbbs | ID 注册 / 在线信令 / 打洞协调（主端口 `PORT`） | 是 | ❌ | **UDP 必须映射**（打洞/注册主通道）；UDP 天然无法过 WAF |
| 21117 | TCP | hbbr | 中继转发（原始字节流，端到端加密，带宽最大） | 是 | ❌ 绝不可 | 长连接大流量，WAF 会截断/限速；直连映射 |
| 21118 | TCP | hbbs | WebSocket 信令（`PORT+2`，仅 Web 客户端用） | 可选 | ❌（或支持 WS 透传的反代） | 桌面/移动客户端不依赖；不用 Web 客户端可不开放 |
| 21119 | TCP | hbbr | WebSocket 中继（`+2`，仅 Web 客户端用） | 可选 | ❌ | 同上 |

## 2. 21114 过 WAF / 反代的注意事项

客户端按约定从 `custom-rendezvous-server` 推导 API 地址：无端口主机 → `http://host:21114`。
若用 HTTPS 反代：

1. **推荐 URL 形态**：`https://rustdesk.example.com`（443）→ 反代到 `pro:21114`。
   客户端会把 `https://…:21114` 的 `:21114` 自动去掉（除非 builtin `allow-https-21114=Y`），
   所以证书域名不要带端口。客户端配置 `api-server = 'https://rustdesk.example.com'`。
2. **请求体大小**：API 默认 body 上限 32MB（`DefaultBodyLimit`），涉及大包/大响应的路径：
   - `POST /api/record`（会话录像分片上传，单次 ≤1MiB、持续累积）
   - `POST /admin/api/geoip/upload`（mmdb 上传，GeoLite2-Country ≈3.4MB，上限 32MB）
   - `GET /admin/api/backup`（pro.db 快照下载，随数据量增长）
   - `POST /api/sysinfo` / `GET /api/peers`（大批量在线查询，64KiB 内）
   WAF 需把 body 上限调到 ≥32MB，或对上述路径做例外（尤其 `backup` 响应不要压缩改写）。
3. **不要缓存/改写**：`/api/*`、`/admin/api/*` 全部动态；`/api/record` 是二进制原始 body
   （不带 JSON Content-Type），反代不要强制 JSON 解析或缓冲重放。
4. **透传头**：不要剥掉 `Authorization`、`Content-Type`、`X-Pro-Secret`；反代应设置/透传
   `X-Real-IP`（或 `X-Forwarded-For`）——pro 在 `trusted_proxies` 命中时用它识别真实客户端 IP
   做登录限速（见第 7 条）；未配受信代理时该头被忽略。
5. **hbbs → pro 的内部调用**：`hbbs` 用 `PRO_API_URL` 访问 `pro /api/internal/hbbs/check`
   （`X-Pro-Secret` 头认证）。**让 hbbs 走内网地址直连 pro（如 docker 网络 `http://pro:21114`），
   不要绕公网/WAF**；若 hbbs 与 pro 分机部署，请保证该内网端口可达。
6. **自定义客户端脚本**：脚本里的 `api-server` 写 HTTPS 域名即可；`key` 就是 hbbs 的 `id_ed25519.pub`。
7. **受信代理（限速按真实客户端 IP）**：pro 的登录/验证码限速按“客户端 IP”计数。放在 WAF/nginx
   反代后面时，请在控制台「设置 → 基础设置 → 受信反向代理（trusted_proxies）」填 WAF/反代出口的
   IP/CIDR（默认 `local` 已含回环与内网网段，如反代与 pro 同机/同 docker 网络无需改）；
   `ip_header` 默认依次读 `X-Real-IP`、`X-Forwarded-For`（取最右侧非受信地址）。
   配好后每个真实客户端独立计数，避免“全站共用一个代理 IP 额度”被误锁。从非受信来源伪造该头会被忽略。

## 3. 不需要公网 / 仅内部使用的端口

| 端口 | 绑定 | 用途 |
|---|---|---|
| hbbs 控制台（21115 的 127.0.0.1 版本） | loopback | 运行时参数查询（`rs`/`aur`/`pr` 等，仅本机） |
| hbbr 控制台（21117 的 127.0.0.1 版本） | loopback | 带宽/黑名单等运行时命令（仅本机） |
| pro 的 21114（若仅通过 WAF 域名对外） | 内网 | 仅供 hbbs 内部网关 + 反代源站 |

> 除 21114 外，pro 不监听任何其他端口；hbbs/hbbr 不发起对外连接（软件更新检查为出站 HTTPS）。

## 4. 一句话方案

- **公网暴露**：`21115/tcp`、`21116/tcp+udp`、`21117/tcp`（桌面/移动端必须）；Web 客户端再加 `21118/tcp`、`21119/tcp`。
- **WAF 只放 21114**：WAF/nginx 443 终结 TLS → `pro:21114`；客户端 API 填 `https://<域名>`。
- 其余端口在防火墙/路由器上做 L4 端口映射即可，**不要**送进 WAF（UDP 21116 尤其不行）。
