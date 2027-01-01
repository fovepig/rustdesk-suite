# v0.9.5 — 官方 WebUI 全功能走查修复：安全审计四页数据映射（时间/枚举/info 形状）

对官方 WebUI 逐页实跑（登录/设备/用户/群组/角色/地址簿/策略/定制客户端/设置×8/审计×4，
含交互式新建/编辑/删除）时发现：安全审计 4 个列表页在注入真实审计数据后显示
「Invalid Date / NaN s / 类型 ? / 字段空白」——compat 的 `/api/audits/*` 字段与官方控制台期望不符。

## 修复（compat.rs）
- **时间字段**：`created_at` / `end_time` 改为 **unix 秒（数字）**（官方前端 `new Date(t*1000)`），
  此前为格式化字符串导致 Invalid Date / NaN s
- **连接日志**：按 guid 合并 `new`（含 auth 富化）与 `close` 两行 → 每个会话一行，
  `end_time` 取 close 行时间；`conn_type` 用数值（0 远程桌面/1 文件/2 端口/3 摄像头/4 终端），
  此前误用 action 字符串；`remote`=被控设备 id、`remote_device_name` 查 devices 表 hostname、
  `local`=主控端 id；`info` 输出 JSON 字符串（含注入 ip），`primary_auth`/`two_factor` 取自上报体
- **文件传输日志**：`type` 数值、`remote`/`remote_device_name`/`local`/`path`（取自上报体）、
  `info` 原样 JSON 字符串
- **风险/异常报警**：`typ` 数值、`device`/`report_device_name`（查 devices）、`info` 取上报体 info
- **控制台操作日志**：`typ`（0 组/1 用户/2 设备/3 地址簿/4 管理员角色/5 主控角色）+ `iop`（1..38）
  由内部 action 映射（user.create→2、user.update→11、user.delete→13、role.*→29/31/30…），
  `operator` 取 data.admin，`info` = detail 对象 JSON 字符串（官方详情列 `k: v` 遍历渲染）
- 删除已无用的 `fmt_ts`

## 走查结论（VM103 官方 WebUI 1.8.8 静态包 + compat v0.9.4/0.9.5）
- 23 个页面全部渲染正常（截图存 Desktop\item\webui-shots\）：登录、欢迎、设备、审计×4、用户、
  用户组、设备组、管理员角色、主控角色、地址簿、策略、定制客户端、设置×8
- 交互实测通过：设备编辑改备注、用户创建（含分组选择）、设备组创建、管理员角色两步创建
  （权限数组落库 257/259）、策略新建+编辑保存 config_options、令牌创建（需选权限）、
  定制客户端创建、地址簿添加 peer、设置→其它 开关提交（id_change_support 往返生效）
- 修复后审计四页正常显示时间/时长/类型/设备名/详情

## 验证
- 注入 conn/file/alarm 上报 + 控制台操作审计后，浏览器重截审计四页核对（时间格式、类型图标、
  被控设备/主控端、时长、认证、详情）
- `tests/smoke_test.py` 187 断言全过（debug+release）；`cargo build` 0 告警
- 版本 0.9.5；资产：rustdesk-pro-0.9.5-linux-amd64.tar.gz
