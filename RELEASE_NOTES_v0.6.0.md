# v0.6.0 — GeoIP 中继（GeoLite2 mmdb）+ 更新按钮/下载代理/本地上传

把「CIDR 规则」和「GeoIP」分开成两套独立能力（CIDR 继续保留）：

## 新增
### GeoIP 中继（国家/地区 → 中继）
- 新增 `geoip.rs`（maxminddb 解析）：读取 GeoLite2-Country.mmdb，按客户端 IP 解析国家 ISO 码
- `geo_rules` 设置：`{"CN":"relay-cn:21117","US":"relay-us:21117","default":"relay-def:21117"}`
- **优先级**：`relay_rules`（CIDR）最优先 → 未命中查 GeoIP 国家规则 → `default` → 回退 hbbs 默认中继
- 控制台「设置 → GeoIP 中继」卡片：
  - **更新 GeoIP** 按钮：`POST /admin/api/geoip/update` 从 GitHub 拉取
    `P3TERX/GeoLite.mmdb`（Geo 分支，GeoLite2-Country.mmdb ~3.4MB），校验为合法 mmdb 后原子写入 `data/geoip/`
  - **GeoIP 下载代理**（可选）：`geoip_proxy` 设置，仅用于这次 GitHub 下载（独立 reqwest 客户端代理，不影响其它请求）；响应不回显代理地址
  - **上传 mmdb**：`POST /admin/api/geoip/upload`（raw body）离线安装本地数据库
  - 状态显示：是否已安装 / 大小 / 数据版本（build_epoch）/ 更新时间；`GET /admin/api/geoip/status`
- `geoip_url` 可覆盖下载源（留空用默认 P3TERX 仓库）

## 验证
- smoke_test（离线部分）：geo 无库时 default 生效、CIDR 优先于 geo、无规则为空、status/settings 形状、非 settings 角色 403
- smoke_test（`SMOKE_TEST_GEOIP=1` 环境门控）：经下载代理真实拉取 GeoLite2-Country.mmdb（3.4MB）→ 状态 present →
  223.5.5.5→CN→relay-cn、8.8.8.8→US→relay-us 全部命中；代理仅通过环境变量传入，不写入仓库
- 上传接口实测：合法 mmdb 返回 build_epoch；非法文件 400 "not a valid mmdb database"

## 资产
- `rustdesk-pro-0.6.0-linux-amd64.tar.gz`
- `rustdesk-server-patched-0.6.0-linux-amd64.tar.gz`（补丁未变，重打包）
