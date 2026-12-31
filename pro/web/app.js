'use strict';
/* RustDesk Suite Pro console — vanilla JS SPA */

const $ = (s, el = document) => el.querySelector(s);
const $$ = (s, el = document) => Array.from(el.querySelectorAll(s));
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const fmtTime = (ts) => (ts ? new Date(ts * 1000).toLocaleString('zh-CN', { hour12: false }) : '-');
const fmtSize = (n) => {
  n = Number(n || 0);
  if (n < 1024) return n + ' B';
  if (n < 1048576) return (n / 1024).toFixed(1) + ' KB';
  if (n < 1073741824) return (n / 1048576).toFixed(1) + ' MB';
  return (n / 1073741824).toFixed(2) + ' GB';
};
const optList = (arr, cur, emptyLabel = '（无）') => {
  let h = `<option value="0">${emptyLabel}</option>`;
  for (const it of arr) {
    const id = it.id ?? it;
    const name = it.name ?? it;
    h += `<option value="${esc(id)}" ${String(id) === String(cur ?? '') ? 'selected' : ''}>${esc(name)}</option>`;
  }
  return h;
};

const S = { token: localStorage.getItem('rdpro_token') || '', user: null, view: 'dashboard', pendingLogin: null, cache: {} };

async function api(path, method = 'GET', body) {
  const headers = {};
  if (S.token) headers['Authorization'] = 'Bearer ' + S.token;
  let payload;
  if (body !== undefined) {
    headers['Content-Type'] = 'application/json';
    payload = typeof body === 'string' ? body : JSON.stringify(body);
  }
  const res = await fetch(path, { method, headers, body: payload });
  const text = await res.text();
  let data = null;
  try { data = text ? JSON.parse(text) : null; } catch (e) { data = text; }
  if (!res.ok) {
    const msg = data && data.error ? data.error : 'HTTP ' + res.status;
    const err = new Error(msg);
    err.status = res.status;
    throw err;
  }
  return data;
}

let toastTimer = null;
function toast(msg, isErr = false) {
  const t = $('#toast');
  t.textContent = msg;
  t.className = 'toast' + (isErr ? ' err' : '');
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => t.classList.add('hidden'), 2600);
}

function openModal(title, bodyHtml, footHtml = '') {
  $('#modal-title').textContent = title;
  $('#modal-body').innerHTML = bodyHtml;
  $('#modal-foot').innerHTML = footHtml;
  $('#modal').classList.remove('hidden');
}
function closeModal() { $('#modal').classList.add('hidden'); }

// ------------------------------------------------------------------ login
function showLogin(msg = '') {
  $('#app').classList.add('hidden');
  $('#login').classList.remove('hidden');
  $('#login-msg').textContent = msg;
  $('#login-pass').value = '';
  setTimeout(() => $('#login-user').focus(), 50);
}

async function afterLogin(token) {
  S.token = token;
  localStorage.setItem('rdpro_token', token);
  const me = await api('/api/currentUser', 'POST', {});
  if (!me.is_admin) {
    S.token = '';
    localStorage.removeItem('rdpro_token');
    throw new Error('该账号不是管理员，无法进入控制台');
  }
  S.user = me;
  $('#login').classList.add('hidden');
  $('#app').classList.remove('hidden');
  $('#who').textContent = `${me.name}（管理员）`;
  navigate('dashboard');
}

async function submitLogin(username, password) {
  const deviceInfo = { os: 'browser', type: 'browser', name: 'web-console' };
  const resp = await api('/api/login', 'POST', { username, password, type: 'account', id: '', uuid: '', autoLogin: true, deviceInfo });
  if (resp.type === 'email_check') {
    S.pendingLogin = resp;
    openModal('两步验证', `
      <div class="form-row"><label>请输入验证器 App 中的 6 位验证码（${esc(resp.user?.name || username)}）</label>
      <input type="text" id="tfa-code" class="inp" style="width:100%" maxlength="6" placeholder="123456"></div>`,
      `<button class="btn primary" id="tfa-go">验证</button>`);
    $('#tfa-go').onclick = async () => {
      try {
        const d2 = await api('/api/login', 'POST', {
          username: resp.user?.name || username, type: 'email_code', tfaCode: $('#tfa-code').value.trim(),
          secret: resp.secret, id: '', uuid: '', autoLogin: true, deviceInfo,
        });
        if (d2.type === 'access_token' && d2.access_token) { closeModal(); await afterLogin(d2.access_token); }
        else throw new Error('登录失败');
      } catch (e) { toast(e.message, true); }
    };
    return;
  }
  if (resp.type === 'access_token' && resp.access_token) { await afterLogin(resp.access_token); }
  else throw new Error('登录失败');
}

// ------------------------------------------------------------------ navigation
function navigate(view) {
  S.view = view;
  $$('#nav a').forEach((a) => a.classList.toggle('active', a.dataset.view === view));
  const fn = VIEWS[view];
  if (fn) fn().catch((e) => { $('#main').innerHTML = `<div class="card">加载失败：${esc(e.message)}</div>`; });
}

const PAGE = { devices: 1, users: 1, audits: 1 };

// ------------------------------------------------------------------ dashboard
async function viewDashboard() {
  const o = await api('/admin/api/overview');
  $('#main').innerHTML = `
    <h2 class="page-title">概览</h2>
    <div class="grid-cards">
      <div class="stat green"><div class="num">${o.devices_online}</div><div class="lab">在线设备</div></div>
      <div class="stat"><div class="num">${o.devices_total}</div><div class="lab">设备总数</div></div>
      <div class="stat blue"><div class="num">${o.users_total}</div><div class="lab">用户数</div></div>
      <div class="stat"><div class="num">${o.groups_total}</div><div class="lab">设备分组</div></div>
      <div class="stat"><div class="num">${o.strategies_total}</div><div class="lab">策略</div></div>
      <div class="stat"><div class="num">${o.ab_profiles_total}</div><div class="lab">共享地址簿</div></div>
      <div class="stat"><div class="num">${o.audits_today}</div><div class="lab">近 24h 审计事件</div></div>
      <div class="stat"><div class="num">${o.records_total}</div><div class="lab">会话录像</div></div>
    </div>
    <div class="sec-title">快速开始</div>
    <div class="card">
      <p class="muted" style="margin-top:0">控制台版本 <b>v${esc(o.version)}</b> · 站点名：${esc(o.site_name || '未设置')}</p>
      <ol style="margin:0;padding-left:20px;line-height:2">
        <li>客户端「ID/中继服务器」指向 hbbs（21116），Key 填 hbbs 的 <span class="mono">id_ed25519.pub</span>；</li>
        <li>客户端「API 服务器」指向本控制台地址（默认 <span class="mono">http://主机:21114</span>），设备会自动上报系统信息并显示在「设备管理」；</li>
        <li>在「用户」里创建账号后，客户端登录页可用该账号登录并同步各自的地址簿；</li>
        <li>在「共享地址簿」创建共享通讯录并授权给用户；在「策略」里定义安全选项并绑定到用户/分组/设备；</li>
        <li>在「设置 → API 令牌」创建令牌后，可用 <span class="mono">rustdesk --deploy --token &lt;token&gt;</span> 或 web 的批量部署接口绑定设备。</li>
      </ol>
    </div>`;
}

// ------------------------------------------------------------------ devices
async function loadRefs() {
  const [users, groups, strategies] = await Promise.all([
    api('/admin/api/users?pageSize=1000').then((r) => r.data).catch(() => []),
    api('/admin/api/device-groups').catch(() => []),
    api('/admin/api/strategies').catch(() => []),
  ]);
  S.cache.users = users; S.cache.groups = groups; S.cache.strategies = strategies;
}

async function viewDevices() {
  await loadRefs();
  const q = S.devicesQ || '';
  const r = await api(`/admin/api/devices?current=${PAGE.devices}&pageSize=20&q=${encodeURIComponent(q)}`);
  const rows = r.data.map((d) => `
    <tr>
      <td><span class="dot ${d.online ? 'on' : 'off'}"></span><span class="mono">${esc(d.id)}</span></td>
      <td>${esc(d.hostname || '-')}<div class="muted" style="font-size:12px">${esc(d.username || '')}</div></td>
      <td>${d.user_name ? `<span class="badge blue">${esc(d.user_name)}</span>` : '<span class="muted">未分配</span>'}</td>
      <td>${d.device_group_name ? `<span class="badge">${esc(d.device_group_name)}</span>` : '<span class="muted">-</span>'}</td>
      <td>${esc(d.os || '-')}<div class="muted" style="font-size:12px">v${esc(d.version || '?')}</div></td>
      <td>${esc(d.note || '')}</td>
      <td class="muted" style="font-size:12px;white-space:nowrap">${d.online ? '在线' : fmtTime(d.last_seen_at)}</td>
      <td class="ops">
        <button class="btn small" data-dact="edit" data-id="${esc(d.id)}">编辑</button>
        <button class="btn small" data-dact="disconnect" data-id="${esc(d.id)}" ${d.online_conns && d.online_conns.length ? '' : 'disabled'}>断开连接</button>
        <button class="btn small" data-dact="sysinfo" data-id="${esc(d.id)}">刷新信息</button>
        <button class="btn small danger" data-dact="del" data-id="${esc(d.id)}">删除</button>
      </td>
    </tr>`).join('');
  $('#main').innerHTML = `
    <h2 class="page-title">设备管理 <span class="muted" style="font-size:13px;font-weight:400">共 ${r.total} 台</span></h2>
    <div class="toolbar">
      <input class="inp" id="dev-q" placeholder="搜索 ID / 主机名 / 用户名 / 备注" value="${esc(q)}" style="width:280px">
      <button class="btn" id="dev-search">搜索</button>
      <span class="grow"></span>
      <button class="btn danger" id="dev-purge">清理离线设备</button>
      <button class="btn" id="dev-refresh">刷新</button>
    </div>
    <table>
      <thead><tr><th>ID</th><th>主机名 / 用户</th><th>归属用户</th><th>分组</th><th>系统</th><th>备注</th><th>最后在线</th><th>操作</th></tr></thead>
      <tbody>${rows || '<tr><td colspan="8" class="empty">暂无设备。客户端配置 API 服务器后会自动上报。</td></tr>'}</tbody>
    </table>
    <div class="pager">第 ${PAGE.devices} 页 · 共 ${r.total} 条 <button class="btn small" id="pg-prev" ${PAGE.devices <= 1 ? 'disabled' : ''}>上一页</button><button class="btn small" id="pg-next" ${PAGE.devices * 20 >= r.total ? 'disabled' : ''}>下一页</button></div>`;
  $('#dev-search').onclick = () => { S.devicesQ = $('#dev-q').value.trim(); PAGE.devices = 1; viewDevices(); };
  $('#dev-q').onkeydown = (e) => { if (e.key === 'Enter') $('#dev-search').click(); };
  $('#dev-refresh').onclick = () => viewDevices();
  $('#pg-prev').onclick = () => { PAGE.devices--; viewDevices(); };
  $('#pg-next').onclick = () => { PAGE.devices++; viewDevices(); };
  $('#dev-purge').onclick = async () => {
    if (!confirm('删除所有离线超过 7 天的设备？')) return;
    const all = await api('/admin/api/devices?pageSize=1000');
    const cut = Date.now() / 1000 - 7 * 86400;
    let n = 0;
    for (const d of all.data) { if (d.last_seen_at < cut) { await api(`/admin/api/devices/${encodeURIComponent(d.id)}`, 'DELETE'); n++; } }
    toast(`已删除 ${n} 台过期设备`); viewDevices();
  };
  $$('[data-dact]').forEach((b) => b.addEventListener('click', async () => {
    const id = b.dataset.id;
    if (b.dataset.dact === 'edit') editDevice(id);
    if (b.dataset.dact === 'disconnect') {
      const res = await api(`/admin/api/devices/${encodeURIComponent(id)}/action`, 'POST', { action: 'disconnect' });
      toast(`已排队断开 ${res.queued?.length ?? 0} 个会话（设备下次心跳生效）`); viewDevices();
    }
    if (b.dataset.dact === 'sysinfo') { await api(`/admin/api/devices/${encodeURIComponent(id)}/action`, 'POST', { action: 'sysinfo' }); toast('已请求设备重新上报信息'); }
    if (b.dataset.dact === 'del') { if (confirm('删除设备 ' + id + '？')) { await api(`/admin/api/devices/${encodeURIComponent(id)}`, 'DELETE'); toast('已删除'); viewDevices(); } }
  }));
}

function editDevice(id) {
  const d = null;
  api(`/admin/api/devices/${encodeURIComponent(id)}`).then((dev) => {
    openModal(`编辑设备 ${id}`, `
      <div class="form-row"><label>备注</label><input type="text" id="de-note" value="${esc(dev.note)}"></div>
      <div class="form-row"><label>归属用户</label><select id="de-user">${optList(S.cache.users, dev.user_id, '（未分配）')}</select></div>
      <div class="form-row"><label>设备分组</label><select id="de-group">${optList(S.cache.groups, dev.device_group_id, '（无分组）')}</select></div>
      <div class="form-row"><label>设备级策略（优先于用户/分组策略）</label><select id="de-strategy">${optList(S.cache.strategies, dev.strategy_id, '（不覆盖）')}</select></div>
      <div class="muted" style="font-size:12px">UUID: ${esc(dev.uuid || '-')} · 在线: ${dev.online ? '是' : '否'} · 最后在线: ${fmtTime(dev.last_seen_at)}</div>`,
      `<button class="btn" onclick="closeModal()">取消</button><button class="btn primary" id="de-save">保存</button>`);
    $('#de-save').onclick = async () => {
      try {
        await api(`/admin/api/devices/${encodeURIComponent(id)}`, 'PUT', {
          note: $('#de-note').value, user_id: Number($('#de-user').value), device_group_id: Number($('#de-group').value),
          strategy_id: Number($('#de-strategy').value),
        });
        closeModal(); toast('已保存'); viewDevices();
      } catch (e) { toast(e.message, true); }
    };
  });
}

// ------------------------------------------------------------------ users
async function viewUsers() {
  await loadRefs();
  const r = await api(`/admin/api/users?current=${PAGE.users}&pageSize=20`);
  const rows = r.data.map((u) => `
    <tr>
      <td>${u.id}</td>
      <td><b>${esc(u.name)}</b>${u.is_admin ? ' <span class="badge blue">管理员</span>' : ''}</td>
      <td>${esc(u.display_name || '')}</td>
      <td>${esc(u.email || '')}</td>
      <td>${u.status === 1 ? '<span class="badge green">正常</span>' : u.status === 0 ? '<span class="badge red">已禁用</span>' : '<span class="badge orange">未验证</span>'}</td>
      <td>${u.tfa_enabled ? '<span class="badge green">已开启</span>' : '<span class="muted">-</span>'}</td>
      <td>${u.device_count}</td>
      <td class="muted" style="font-size:12px;white-space:nowrap">${fmtTime(u.last_login_at)}</td>
      <td class="ops">
        <button class="btn small" data-uact="edit" data-id="${u.id}">编辑</button>
        <button class="btn small" data-uact="pw" data-id="${u.id}">重置密码</button>
        <button class="btn small" data-uact="tfa" data-id="${u.id}" data-on="${u.tfa_enabled ? 1 : 0}">${u.tfa_enabled ? '关闭2FA' : '开启2FA'}</button>
        <button class="btn small danger" data-uact="del" data-id="${u.id}">删除</button>
      </td>
    </tr>`).join('');
  $('#main').innerHTML = `
    <h2 class="page-title">用户 <span class="muted" style="font-size:13px;font-weight:400">共 ${r.total} 人</span></h2>
    <div class="toolbar"><button class="btn primary" id="u-new">新建用户</button><span class="grow"></span><button class="btn" id="u-refresh">刷新</button></div>
    <table>
      <thead><tr><th>ID</th><th>用户名</th><th>显示名</th><th>邮箱</th><th>状态</th><th>2FA</th><th>设备数</th><th>最近登录</th><th>操作</th></tr></thead>
      <tbody>${rows || '<tr><td colspan="9" class="empty">暂无用户</td></tr>'}</tbody>
    </table>
    <div class="pager">第 ${PAGE.users} 页 · 共 ${r.total} 条 <button class="btn small" id="pg-prev" ${PAGE.users <= 1 ? 'disabled' : ''}>上一页</button><button class="btn small" id="pg-next" ${PAGE.users * 20 >= r.total ? 'disabled' : ''}>下一页</button></div>`;
  $('#u-new').onclick = () => editUser(null);
  $('#u-refresh').onclick = () => viewUsers();
  $('#pg-prev').onclick = () => { PAGE.users--; viewUsers(); };
  $('#pg-next').onclick = () => { PAGE.users++; viewUsers(); };
  $$('[data-uact]').forEach((b) => b.addEventListener('click', async () => {
    const id = Number(b.dataset.id);
    const act = b.dataset.uact;
    if (act === 'edit') editUser(r.data.find((x) => x.id === id));
    if (act === 'pw') {
      openModal('重置密码', `<div class="form-row"><label>新密码</label><input type="text" id="pw-new" value=""></div>`,
        `<button class="btn" onclick="closeModal()">取消</button><button class="btn primary" id="pw-save">保存</button>`);
      $('#pw-save').onclick = async () => {
        try { await api(`/admin/api/users/${id}/password`, 'POST', { password: $('#pw-new').value }); closeModal(); toast('密码已重置，旧登录会话已失效'); }
        catch (e) { toast(e.message, true); }
      };
    }
    if (act === 'tfa') {
      const enable = b.dataset.on !== '1';
      if (!enable) { if (!confirm('关闭该用户的 2FA？')) return; await api(`/admin/api/users/${id}/tfa`, 'POST', { enable: false }); toast('已关闭'); viewUsers(); return; }
      const res = await api(`/admin/api/users/${id}/tfa`, 'POST', { enable: true });
      openModal('已开启 2FA', `
        <p>请让用户把下面的密钥添加到验证器 App（TOTP，6 位，30 秒）：</p>
        <div class="form-row"><label>密钥（Base32）</label><input type="text" class="mono" value="${esc(res.secret)}" readonly style="width:100%"></div>
        <div class="form-row"><label>otpauth 链接</label><textarea readonly>${esc(res.otpauth)}</textarea></div>`,
        `<button class="btn primary" onclick="closeModal();">完成</button>`);
      $('#modal-close').onclick = () => { closeModal(); viewUsers(); };
    }
    if (act === 'del') { if (confirm('删除用户 ' + id + '？其设备将变为未分配')) { await api(`/admin/api/users/${id}`, 'DELETE'); toast('已删除'); viewUsers(); } }
  }));
}

function editUser(u) {
  const isNew = !u;
  u = u || { name: '', display_name: '', email: '', note: '', status: 1, is_admin: false, strategy_id: null };
  openModal(isNew ? '新建用户' : `编辑用户 ${u.name}`, `
    <div class="form-row2">
      <div class="form-row"><label>用户名 *</label><input type="text" id="ue-name" value="${esc(u.name)}" ${isNew ? '' : 'disabled'}></div>
      <div class="form-row"><label>显示名</label><input type="text" id="ue-disp" value="${esc(u.display_name)}"></div>
    </div>
    <div class="form-row2">
      <div class="form-row"><label>邮箱</label><input type="text" id="ue-email" value="${esc(u.email)}"></div>
      <div class="form-row"><label>${isNew ? '密码（留空自动生成）' : '状态'}</label>${isNew ? '<input type="text" id="ue-pass" value="">' : `<select id="ue-status"><option value="1" ${u.status === 1 ? 'selected' : ''}>正常</option><option value="0" ${u.status === 0 ? 'selected' : ''}>禁用</option></select>`}</div>
    </div>
    <div class="form-row"><label>备注</label><input type="text" id="ue-note" value="${esc(u.note)}"></div>
    <div class="form-row"><label>绑定策略</label><select id="ue-strategy">${optList(S.cache.strategies, u.strategy_id, '（无）')}</select></div>
    <div class="form-row"><label class="chk"><input type="checkbox" id="ue-admin" ${u.is_admin ? 'checked' : ''}> 管理员（可登录本控制台）</label></div>`,
    `<button class="btn" onclick="closeModal()">取消</button><button class="btn primary" id="ue-save">保存</button>`);
  $('#ue-save').onclick = async () => {
    try {
      if (isNew) {
        const r = await api('/admin/api/users', 'POST', {
          name: $('#ue-name').value.trim(), display_name: $('#ue-disp').value, email: $('#ue-email').value,
          note: $('#ue-note').value, strategy_id: Number($('#ue-strategy').value) || 0,
          is_admin: $('#ue-admin').checked, password: $('#ue-pass').value,
        });
        closeModal(); toast(r.generated_password ? `已创建，初始密码：${r.generated_password}` : '已创建'); viewUsers();
      } else {
        await api(`/admin/api/users/${u.id}`, 'PUT', {
          display_name: $('#ue-disp').value, email: $('#ue-email').value, note: $('#ue-note').value,
          status: Number($('#ue-status').value), strategy_id: Number($('#ue-strategy').value) || 0, is_admin: $('#ue-admin').checked,
        });
        closeModal(); toast('已保存'); viewUsers();
      }
    } catch (e) { toast(e.message, true); }
  };
}

// ------------------------------------------------------------------ groups
async function viewGroups() {
  await loadRefs();
  const list = await api('/admin/api/device-groups');
  const rows = list.map((g) => `
    <tr>
      <td>${g.id}</td><td><b>${esc(g.name)}</b></td><td>${esc(g.note || '')}</td>
      <td>${g.strategy_name ? `<span class="badge blue">${esc(g.strategy_name)}</span>` : '<span class="muted">-</span>'}</td>
      <td>${g.device_count}</td>
      <td class="ops"><button class="btn small" data-gact="edit" data-id="${g.id}">编辑</button><button class="btn small danger" data-gact="del" data-id="${g.id}">删除</button></td>
    </tr>`).join('');
  $('#main').innerHTML = `
    <h2 class="page-title">设备分组</h2>
    <div class="toolbar"><button class="btn primary" id="g-new">新建分组</button><span class="grow"></span><button class="btn" id="g-refresh">刷新</button></div>
    <table><thead><tr><th>ID</th><th>名称</th><th>说明</th><th>策略</th><th>设备数</th><th>操作</th></tr></thead>
    <tbody>${rows || '<tr><td colspan="6" class="empty">暂无分组</td></tr>'}</tbody></table>
    <div class="muted" style="margin-top:10px;font-size:12px">在「设备管理 → 编辑」中把设备分配到分组；分组可直接绑定策略。</div>`;
  $('#g-new').onclick = () => editGroup(null);
  $('#g-refresh').onclick = () => viewGroups();
  $$('[data-gact]').forEach((b) => b.addEventListener('click', async () => {
    const id = Number(b.dataset.id);
    if (b.dataset.gact === 'edit') editGroup(list.find((x) => x.id === id));
    if (b.dataset.gact === 'del') { if (confirm('删除分组？组内设备将变为未分组')) { await api(`/admin/api/device-groups/${id}`, 'DELETE'); toast('已删除'); viewGroups(); } }
  }));
}

function editGroup(g) {
  const isNew = !g;
  g = g || { name: '', note: '', strategy_id: null };
  openModal(isNew ? '新建分组' : '编辑分组', `
    <div class="form-row"><label>名称 *</label><input type="text" id="ge-name" value="${esc(g.name)}"></div>
    <div class="form-row"><label>说明</label><input type="text" id="ge-note" value="${esc(g.note || '')}"></div>
    <div class="form-row"><label>策略</label><select id="ge-strategy">${optList(S.cache.strategies, g.strategy_id, '（无）')}</select></div>`,
    `<button class="btn" onclick="closeModal()">取消</button><button class="btn primary" id="ge-save">保存</button>`);
  $('#ge-save').onclick = async () => {
    try {
      const body = { name: $('#ge-name').value.trim(), note: $('#ge-note').value, strategy_id: Number($('#ge-strategy').value) || 0 };
      if (isNew) await api('/admin/api/device-groups', 'POST', body);
      else await api(`/admin/api/device-groups/${g.id}`, 'PUT', body);
      closeModal(); toast('已保存'); viewGroups();
    } catch (e) { toast(e.message, true); }
  };
}

// ------------------------------------------------------------------ strategies
const STRATEGY_KEYS = [
  ['access-mode', '访问模式', ['full-control', 'view', 'screen-capture', '']],
  ['approve-mode', '点击确认模式', ['password-click', 'temporary-password', 'permanent-password', '']],
  ['verification-method', '验证方式', ['use-permanent-password', 'use-temporary-password', 'use-both-passwords', '']],
  ['enable-keyboard', '允许键盘', ['Y', 'N']],
  ['enable-clipboard', '允许剪贴板', ['Y', 'N']],
  ['enable-file-transfer', '允许文件传输', ['Y', 'N']],
  ['enable-audio', '允许音频', ['Y', 'N']],
  ['enable-terminal', '允许终端', ['Y', 'N']],
  ['enable-tunnel', '允许隧道', ['Y', 'N']],
  ['enable-remote-restart', '允许远程重启', ['Y', 'N']],
  ['enable-record-session', '允许录制会话', ['Y', 'N']],
  ['enable-block-input', '允许屏蔽输入', ['Y', 'N']],
  ['enable-privacy-mode', '允许隐私模式', ['Y', 'N']],
  ['enable-camera', '允许摄像头', ['Y', 'N']],
  ['enable-remote-printer', '允许远程打印', ['Y', 'N']],
  ['allow-remote-config-modification', '允许修改配置', ['Y', 'N']],
  ['allow-hide-cm', '允许隐藏连接管理', ['Y', 'N']],
  ['enable-lan-discovery', '局域网发现', ['Y', 'N']],
  ['direct-server', '直连服务器', []],
  ['direct-access-port', '直连端口', []],
  ['temporary-password-length', '临时密码长度', ['6', '8', '10']],
  ['allow-numeric-one-time-password', '允许纯数字一次性密码', ['Y', 'N']],
  ['allow-auto-disconnect', '允许自动断开', ['Y', 'N']],
  ['auto-disconnect-timeout', '自动断开超时(秒)', []],
  ['whitelist', 'IP 白名单', []],
  ['ip-blacklist', 'IP 黑名单', []],
  ['id-whitelist', 'ID 白名单', []],
  ['allow-remove-wallpaper', '允许移除壁纸', ['Y', 'N']],
  ['allow-only-conn-window-open', '仅允许连接窗口打开', ['Y', 'N']],
];

async function viewStrategies() {
  const list = await api('/admin/api/strategies');
  const rows = list.map((s) => `
    <tr>
      <td>${s.id}</td><td><b>${esc(s.name)}</b></td>
      <td>${Object.entries(s.config_options || {}).map(([k, v]) => `<span class="badge">${esc(k)}=${esc(v)}</span>`).join('') || '<span class="muted">-</span>'}</td>
      <td class="muted" style="font-size:12px">${fmtTime(s.updated_at)}</td>
      <td class="ops"><button class="btn small" data-sact="edit" data-id="${s.id}">编辑</button><button class="btn small danger" data-sact="del" data-id="${s.id}">删除</button></td>
    </tr>`).join('');
  $('#main').innerHTML = `
    <h2 class="page-title">策略（安全设置同步）</h2>
    <div class="toolbar"><button class="btn primary" id="s-new">新建策略</button><span class="grow"></span><button class="btn" id="s-refresh">刷新</button></div>
    <table><thead><tr><th>ID</th><th>名称</th><th>配置项</th><th>更新时间</th><th>操作</th></tr></thead>
    <tbody>${rows || '<tr><td colspan="5" class="empty">暂无策略</td></tr>'}</tbody></table>
    <div class="muted" style="margin-top:10px;font-size:12px">策略通过客户端心跳（/api/heartbeat）下发并按「设备 → 用户 → 分组」优先级生效；已绑定到用户（用户页）、分组（分组页）或设备（设备页）。</div>`;
  $('#s-new').onclick = () => editStrategy(null);
  $('#s-refresh').onclick = () => viewStrategies();
  $$('[data-sact]').forEach((b) => b.addEventListener('click', async () => {
    const id = Number(b.dataset.id);
    if (b.dataset.sact === 'edit') editStrategy(list.find((x) => x.id === id));
    if (b.dataset.sact === 'del') { if (confirm('删除策略？绑定将被清除')) { await api(`/admin/api/strategies/${id}`, 'DELETE'); toast('已删除'); viewStrategies(); } }
  }));
}

function editStrategy(s) {
  const isNew = !s;
  s = s || { name: '', config_options: {}, extra: {} };
  const kvRow = (k = '', v = '') => {
    const opts = STRATEGY_KEYS.map(([key]) => `<option value="${key}" ${key === k ? 'selected' : ''}>${key}</option>`).join('');
    return `<tr><td><select class="kv-k"><option value="">自定义键…</option>${opts}</select><input type="text" class="kv-kc" placeholder="配置键" value="${k && !STRATEGY_KEYS.some(([x]) => x === k) ? esc(k) : ''}"></td>
      <td><input type="text" class="kv-v" value="${esc(v)}"></td><td><button class="btn small danger kv-del">删</button></td></tr>`;
  };
  const entries = Object.entries(s.config_options || {});
  openModal(isNew ? '新建策略' : `编辑策略 ${s.name}`, `
    <div class="form-row"><label>策略名 *</label><input type="text" id="se-name" value="${esc(s.name)}"></div>
    <div class="form-row"><label>配置项（config_options：键 → 值；空值删除该项）</label>
      <table class="kv-table"><tbody id="se-rows">${(entries.length ? entries : [['', '']]).map(([k, v]) => kvRow(k, v)).join('')}</tbody></table>
      <button class="btn small" id="se-addrow" style="margin-top:8px">+ 添加配置项</button>
    </div>
    <div class="form-row"><label>扩展字段 extra（JSON，可留空 {}）</label><textarea id="se-extra">${esc(JSON.stringify(s.extra || {}, null, 2))}</textarea></div>`,
    `<button class="btn" onclick="closeModal()">取消</button><button class="btn primary" id="se-save">保存</button>`);
  const wireRow = (tr) => {
    $('.kv-del', tr).onclick = () => tr.remove();
    $('.kv-k', tr).onchange = () => { if ($('.kv-k', tr).value) $('.kv-kc', tr).value = $('.kv-k', tr).value; };
  };
  $$('#se-rows tr').forEach(wireRow);
  $('#se-addrow').onclick = () => {
    const tb = $('#se-rows');
    const tmp = document.createElement('tbody');
    tmp.innerHTML = kvRow();
    const tr = tmp.firstElementChild;
    tb.appendChild(tr); wireRow(tr);
  };
  $('#se-save').onclick = async () => {
    try {
      const cfg = {};
      $$('#se-rows tr').forEach((tr) => {
        const k = ($('.kv-kc', tr).value || $('.kv-k', tr).value || '').trim();
        const v = $('.kv-v', tr).value;
        if (k) cfg[k] = v;
      });
      let extra = {};
      try { extra = JSON.parse($('#se-extra').value || '{}'); } catch (e) { throw new Error('extra 不是合法 JSON'); }
      const body = { name: $('#se-name').value.trim(), config_options: cfg, extra };
      if (isNew) await api('/admin/api/strategies', 'POST', body);
      else await api(`/admin/api/strategies/${s.id}`, 'PUT', body);
      closeModal(); toast('已保存'); viewStrategies();
    } catch (e) { toast(e.message, true); }
  };
}

// ------------------------------------------------------------------ shared address books
let currentAb = null;
async function viewAddressbook() {
  await loadRefs();
  if (currentAb) return viewAbPeers(currentAb);
  const list = await api('/admin/api/ab-profiles');
  const rows = list.map((p) => `
    <tr>
      <td><b>${esc(p.name)}</b><div class="muted mono" style="font-size:11px">${esc(p.guid)}</div></td>
      <td>${esc(p.owner || '-')}</td><td>${p.peers_count}</td>
      <td>${(p.grants || []).map((g) => `<span class="badge blue">${esc(g.user_name || g.user_id)}·${g.rule === 3 ? '完全控制' : g.rule === 2 ? '读写' : '只读'}</span>`).join('') || '<span class="muted">未授权</span>'}</td>
      <td>${esc(p.note || '')}</td>
      <td class="ops">
        <button class="btn small" data-aact="peers" data-guid="${esc(p.guid)}">管理联系人</button>
        <button class="btn small" data-aact="grants" data-guid="${esc(p.guid)}">授权</button>
        <button class="btn small" data-aact="edit" data-guid="${esc(p.guid)}">编辑</button>
        <button class="btn small danger" data-aact="del" data-guid="${esc(p.guid)}">删除</button>
      </td>
    </tr>`).join('');
  $('#main').innerHTML = `
    <h2 class="page-title">共享地址簿</h2>
    <div class="toolbar"><button class="btn primary" id="ab-new">新建地址簿</button><span class="grow"></span><button class="btn" id="ab-refresh">刷新</button></div>
    <table><thead><tr><th>名称</th><th>所有者</th><th>联系人数</th><th>授权</th><th>说明</th><th>操作</th></tr></thead>
    <tbody>${rows || '<tr><td colspan="6" class="empty">暂无共享地址簿。每个用户还各自拥有「我的地址簿」（个人）。</td></tr>'}</tbody></table>
    <div class="muted" style="margin-top:10px;font-size:12px">规则：1=只读 · 2=读写 · 3=完全控制（所有者默认为完全控制）。客户端登录后会自动同步被授权的地址簿。</div>`;
  $('#ab-new').onclick = () => editAbProfile(null);
  $('#ab-refresh').onclick = () => viewAddressbook();
  $$('[data-aact]').forEach((b) => b.addEventListener('click', async () => {
    const guid = b.dataset.guid;
    const p = list.find((x) => x.guid === guid);
    if (b.dataset.aact === 'peers') { currentAb = p; viewAbPeers(p); }
    if (b.dataset.aact === 'edit') editAbProfile(p);
    if (b.dataset.aact === 'del') { if (confirm('删除共享地址簿「' + p.name + '」？')) { await api(`/admin/api/ab-profiles/${guid}`, 'DELETE'); toast('已删除'); viewAddressbook(); } }
    if (b.dataset.aact === 'grants') grantModal(p);
  }));
}

function editAbProfile(p) {
  const isNew = !p;
  p = p || { name: '', note: '', owner_id: 0, info: {}, rule: 1 };
  openModal(isNew ? '新建共享地址簿' : '编辑地址簿', `
    <div class="form-row"><label>名称 *</label><input type="text" id="ae-name" value="${esc(p.name)}"></div>
    <div class="form-row"><label>所有者</label><select id="ae-owner"><option value="0">（机构/无）</option>${S.cache.users.map((u) => `<option value="${u.id}" ${u.id === p.owner_id ? 'selected' : ''}>${esc(u.name)}</option>`).join('')}</select></div>
    <div class="form-row"><label>说明</label><input type="text" id="ae-note" value="${esc(p.note || '')}"></div>
    <div class="form-row"><label>默认口令（写入 info.password，客户端按需使用）</label><input type="text" id="ae-pass" value="${esc(p.info?.password || '')}"></div>`,
    `<button class="btn" onclick="closeModal()">取消</button><button class="btn primary" id="ae-save">保存</button>`);
  $('#ae-save').onclick = async () => {
    try {
      const info = Object.assign({}, p.info || {});
      const pw = $('#ae-pass').value;
      if (pw) info.password = pw; else delete info.password;
      const body = { name: $('#ae-name').value.trim(), note: $('#ae-note').value, owner_id: Number($('#ae-owner').value), info };
      if (isNew) await api('/admin/api/ab-profiles', 'POST', body);
      else await api(`/admin/api/ab-profiles/${p.guid}`, 'PUT', body);
      closeModal(); toast('已保存'); viewAddressbook();
    } catch (e) { toast(e.message, true); }
  };
}

function grantModal(p) {
  const rows = (p.grants || []).map((g) => `<tr><td>${esc(g.user_name || g.user_id)}</td><td>${g.rule}</td><td><button class="btn small danger" data-gr-del="${g.user_id}">撤销</button></td></tr>`).join('');
  openModal(`授权 · ${p.name}`, `
    <table><thead><tr><th>用户</th><th>规则</th><th></th></tr></thead><tbody>${rows || '<tr><td colspan="3" class="empty">尚未授权</td></tr>'}</tbody></table>
    <div class="form-row2" style="margin-top:14px">
      <div class="form-row"><label>添加用户</label><select id="gr-user">${S.cache.users.map((u) => `<option value="${u.id}">${esc(u.name)}</option>`).join('')}</select></div>
      <div class="form-row"><label>规则</label><select id="gr-rule"><option value="1">1 只读</option><option value="2">2 读写</option><option value="3">3 完全控制</option></select></div>
    </div>`,
    `<button class="btn" onclick="closeModal()">关闭</button><button class="btn primary" id="gr-add">添加授权</button>`);
  const reload = async () => {
    const list = await api('/admin/api/ab-profiles');
    const fresh = list.find((x) => x.guid === p.guid);
    grantModal(fresh);
  };
  $('#gr-add').onclick = async () => {
    try { await api(`/admin/api/ab-profiles/${p.guid}/grants`, 'POST', { user_id: Number($('#gr-user').value), rule: Number($('#gr-rule').value) }); toast('已授权'); reload(); }
    catch (e) { toast(e.message, true); }
  };
  $$('[data-gr-del]').forEach((b) => b.addEventListener('click', async () => {
    await api(`/admin/api/ab-profiles/${p.guid}/grants/${b.dataset.grDel}`, 'DELETE'); toast('已撤销'); reload();
  }));
}

async function viewAbPeers(p) {
  let peers = [];
  try { peers = (await api(`/api/ab/peers?ab=${encodeURIComponent(p.guid)}&pageSize=1000`, 'POST', '')).data || []; } catch (e) { toast(e.message, true); }
  let tags = [];
  try { tags = await api(`/api/ab/tags/${p.guid}`, 'POST', ''); } catch (e) { }
  const rows = peers.map((x) => `
    <tr>
      <td class="mono">${esc(x.id)}</td><td>${esc(x.alias || '')}</td>
      <td>${(x.tags || []).map((t) => `<span class="badge">${esc(t)}</span>`).join('')}</td>
      <td>${esc(x.hostname || '')}</td><td>${esc(x.platform || '')}</td><td>${esc(x.password || '')}</td><td>${esc(x.note || '')}</td>
      <td class="ops"><button class="btn small" data-pact="edit" data-id="${esc(x.id)}">编辑</button><button class="btn small danger" data-pact="del" data-id="${esc(x.id)}">删除</button></td>
    </tr>`).join('');
  $('#main').innerHTML = `
    <h2 class="page-title">共享地址簿 · ${esc(p.name)} <button class="btn small" id="ab-back">← 返回列表</button></h2>
    <div class="toolbar">
      <span class="muted">标签：${tags.map((t) => `<span class="badge" style="background:#${(t.color >>> 0).toString(16).padStart(8, '0').slice(2)}22">${esc(t.name)}</span>`).join('') || '无'}</span>
      <span class="grow"></span>
      <button class="btn" id="ab-addtag">+ 标签</button>
      <button class="btn primary" id="ae-addpeer">+ 添加联系人</button>
    </div>
    <table><thead><tr><th>ID</th><th>别名</th><th>标签</th><th>主机名</th><th>平台</th><th>密码</th><th>备注</th><th>操作</th></tr></thead>
    <tbody>${rows || '<tr><td colspan="8" class="empty">暂无联系人</td></tr>'}</tbody></table>`;
  $('#ab-back').onclick = () => { currentAb = null; viewAddressbook(); };
  $('#ae-addpeer').onclick = () => {
    openModal('添加联系人', `
      <div class="form-row"><label>设备 ID *</label><input type="text" id="pe-id" class="mono"></div>
      <div class="form-row"><label>别名</label><input type="text" id="pe-alias"></div>
      <div class="form-row"><label>标签（逗号分隔）</label><input type="text" id="pe-tags"></div>
      <div class="form-row"><label>密码</label><input type="text" id="pe-pass"></div>
      <div class="form-row"><label>备注</label><input type="text" id="pe-note"></div>`,
      `<button class="btn" onclick="closeModal()">取消</button><button class="btn primary" id="pe-save">添加</button>`);
    $('#pe-save').onclick = async () => {
      try {
        await api(`/api/ab/peer/add/${p.guid}`, 'POST', {
          id: $('#pe-id').value.trim(), alias: $('#pe-alias').value,
          tags: $('#pe-tags').value.split(',').map((s) => s.trim()).filter(Boolean),
          password: $('#pe-pass').value, note: $('#pe-note').value,
        });
        closeModal(); toast('已添加'); viewAbPeers(p);
      } catch (e) { toast(e.message, true); }
    };
  };
  $('#ab-addtag').onclick = () => {
    openModal('添加标签', `<div class="form-row"><label>标签名</label><input type="text" id="tg-name"></div>
      <div class="form-row"><label>颜色（如 0xff2196f3）</label><input type="text" id="tg-color" value="0xff2196f3"></div>`,
      `<button class="btn" onclick="closeModal()">取消</button><button class="btn primary" id="tg-save">添加</button>`);
    $('#tg-save').onclick = async () => {
      try {
        let c = 0;
        try { c = Number($('#tg-color').value) >>> 0; } catch (e) { c = 0; }
        await api(`/api/ab/tag/add/${p.guid}`, 'POST', { name: $('#tg-name').value.trim(), color: c });
        closeModal(); viewAbPeers(p);
      } catch (e) { toast(e.message, true); }
    };
  };
  $$('[data-pact]').forEach((b) => b.addEventListener('click', async () => {
    const id = b.dataset.id;
    if (b.dataset.pact === 'del') {
      if (!confirm('删除联系人 ' + id + '？')) return;
      await api(`/api/ab/peer/${p.guid}`, 'DELETE', [id]);
      toast('已删除'); viewAbPeers(p);
    } else {
      const x = peers.find((q) => q.id === id);
      openModal('编辑联系人 ' + id, `
        <div class="form-row"><label>别名</label><input type="text" id="px-alias" value="${esc(x.alias || '')}"></div>
        <div class="form-row"><label>标签（逗号分隔）</label><input type="text" id="px-tags" value="${esc((x.tags || []).join(','))}"></div>
        <div class="form-row"><label>密码</label><input type="text" id="px-pass" value="${esc(x.password || '')}"></div>
        <div class="form-row"><label>备注</label><input type="text" id="px-note" value="${esc(x.note || '')}"></div>`,
        `<button class="btn" onclick="closeModal()">取消</button><button class="btn primary" id="px-save">保存</button>`);
      $('#px-save').onclick = async () => {
        try {
          await api(`/api/ab/peer/update/${p.guid}`, 'PUT', {
            id, alias: $('#px-alias').value, password: $('#px-pass').value, note: $('#px-note').value,
            tags: $('#px-tags').value.split(',').map((s) => s.trim()).filter(Boolean),
          });
          closeModal(); toast('已保存'); viewAbPeers(p);
        } catch (e) { toast(e.message, true); }
      };
    }
  }));
}

// ------------------------------------------------------------------ audits
const AUDIT_TABS = [['', '全部'], ['conn', '连接'], ['file', '文件传输'], ['alarm', '告警'], ['login', '登录']];
async function viewAudits() {
  const kind = S.auditKind ?? '';
  const q = S.auditQ || '';
  const r = await api(`/admin/api/audits?current=${PAGE.audits}&pageSize=50&kind=${encodeURIComponent(kind)}&q=${encodeURIComponent(q)}`);
  const kindBadge = (k) => ({ conn: 'blue', file: 'green', alarm: 'red', login: '' }[k] || '');
  const rows = r.data.map((a) => `
    <tr>
      <td class="muted" style="white-space:nowrap;font-size:12px">${fmtTime(a.time)}</td>
      <td><span class="badge ${kindBadge(a.kind)}">${esc(a.kind)}</span></td>
      <td class="mono">${esc(a.device_id || '-')}</td>
      <td>${esc(a.peer_name || a.peer_id || '-')}</td>
      <td>${esc(a.action || '')}${a.kind === 'file' ? ' · ' + (a.typ === 0 ? '发送' : '接收') : ''}${a.kind === 'alarm' ? ' · 类型' + a.typ : ''}</td>
      <td>${esc(a.ip || '')}</td>
      <td>${esc(a.note || '')}</td>
      <td class="ops"><button class="btn small" data-aud="view" data-id="${a.id}">详情</button></td>
    </tr>`).join('');
  $('#main').innerHTML = `
    <h2 class="page-title">审计日志 <span class="muted" style="font-size:13px;font-weight:400">共 ${r.total} 条</span></h2>
    <div class="tabs">${AUDIT_TABS.map(([k, label]) => `<span class="tab ${k === kind ? 'active' : ''}" data-akind="${k}">${label}</span>`).join('')}</div>
    <div class="toolbar"><input class="inp" id="aud-q" placeholder="搜索设备 ID / 对端 / IP / 备注" value="${esc(q)}" style="width:280px"><button class="btn" id="aud-search">搜索</button><span class="grow"></span><button class="btn" id="aud-refresh">刷新</button></div>
    <table><thead><tr><th>时间</th><th>类型</th><th>被控设备</th><th>对端</th><th>事件</th><th>IP</th><th>备注</th><th></th></tr></thead>
    <tbody>${rows || '<tr><td colspan="8" class="empty">暂无审计记录。客户端连接/文件传输/告警会自动上报。</td></tr>'}</tbody></table>
    <div class="pager">第 ${PAGE.audits} 页 · 共 ${r.total} 条 <button class="btn small" id="pg-prev" ${PAGE.audits <= 1 ? 'disabled' : ''}>上一页</button><button class="btn small" id="pg-next" ${PAGE.audits * 50 >= r.total ? 'disabled' : ''}>下一页</button></div>`;
  $$('[data-akind]').forEach((t) => t.onclick = () => { S.auditKind = t.dataset.akind; PAGE.audits = 1; viewAudits(); });
  $('#aud-search').onclick = () => { S.auditQ = $('#aud-q').value.trim(); PAGE.audits = 1; viewAudits(); };
  $('#aud-q').onkeydown = (e) => { if (e.key === 'Enter') $('#aud-search').click(); };
  $('#aud-refresh').onclick = () => viewAudits();
  $('#pg-prev').onclick = () => { PAGE.audits--; viewAudits(); };
  $('#pg-next').onclick = () => { PAGE.audits++; viewAudits(); };
  $$('[data-aud]').forEach((b) => b.addEventListener('click', () => {
    const a = r.data.find((x) => String(x.id) === b.dataset.id);
    openModal('审计详情', `<pre class="code">${esc(JSON.stringify(a, null, 2))}</pre>`, `<button class="btn primary" onclick="closeModal()">关闭</button>`);
  }));
}

// ------------------------------------------------------------------ records
async function viewRecords() {
  const list = await api('/admin/api/records');
  const rows = list.map((x) => `
    <tr><td>${x.id}</td><td class="mono">${esc(x.name)}</td><td>${fmtSize(x.size)}</td>
    <td class="muted" style="font-size:12px">${fmtTime(x.updated_at)}</td>
    <td class="ops"><button class="btn small" data-ract="dl" data-id="${x.id}" data-name="${esc(x.name)}">下载</button><button class="btn small danger" data-ract="del" data-id="${x.id}">删除</button></td></tr>`).join('');
  $('#main').innerHTML = `
    <h2 class="page-title">会话记录</h2>
    <div class="toolbar"><span class="muted">客户端开启会话录制并上传（/api/record）后显示在这里。</span><span class="grow"></span><button class="btn" id="r-refresh">刷新</button></div>
    <table><thead><tr><th>ID</th><th>文件名</th><th>大小</th><th>更新时间</th><th>操作</th></tr></thead>
    <tbody>${rows || '<tr><td colspan="5" class="empty">暂无录制文件</td></tr>'}</tbody></table>`;
  $('#r-refresh').onclick = () => viewRecords();
  $$('[data-ract]').forEach((b) => b.addEventListener('click', async () => {
    const id = b.dataset.id;
    if (b.dataset.ract === 'del') { if (confirm('删除录制文件？')) { await api(`/admin/api/records/${id}`, 'DELETE'); toast('已删除'); viewRecords(); } }
    if (b.dataset.ract === 'dl') {
      const res = await fetch(`/admin/api/records/${id}/download`, { headers: { Authorization: 'Bearer ' + S.token } });
      if (!res.ok) { toast('下载失败', true); return; }
      const blob = await res.blob();
      const a = document.createElement('a');
      a.href = URL.createObjectURL(blob); a.download = b.dataset.name; a.click();
      setTimeout(() => URL.revokeObjectURL(a.href), 5000);
    }
  }));
}

// ------------------------------------------------------------------ client generator
async function viewClientGen() {
  $('#main').innerHTML = `
    <h2 class="page-title">客户端生成器</h2>
    <div class="card" style="max-width:720px">
      <div class="form-row"><label>服务器地址（客户端 custom-rendezvous-server，如 rustdesk.example.com 或 host:21116）*</label><input type="text" id="cg-server" class="inp" style="width:100%" placeholder="rustdesk.example.com"></div>
      <div class="form-row"><label>API 地址（默认 http://服务器:21114）</label><input type="text" id="cg-api" class="inp" style="width:100%" placeholder="http://rustdesk.example.com:21114"></div>
      <div class="form-row"><label>Key（hbbs 的 id_ed25519.pub 内容）</label><input type="text" id="cg-key" class="inp" style="width:100%" placeholder="可选"></div>
      <button class="btn primary" id="cg-go">生成</button>
    </div>
    <div id="cg-out" style="margin-top:16px"></div>`;
  $('#cg-go').onclick = async () => {
    try {
      const r = await api('/admin/api/client-gen', 'POST', { server: $('#cg-server').value.trim(), api_server: $('#cg-api').value.trim(), key: $('#cg-key').value.trim() });
      const block = (title, code) => `<div class="codeblock-wrap"><div class="code-head"><b>${title}</b><button class="btn small" data-copy="1">复制</button></div><pre class="code">${esc(code)}</pre></div>`;
      $('#cg-out').innerHTML = block('RustDesk2.toml（配置内容）', r.config_toml) + block('Windows 一键配置（PowerShell）', r.windows_ps1) +
        block('Linux 一键配置（sh）', r.linux_sh) + block('macOS 一键配置（sh）', r.macos_sh) +
        `<div class="muted">客户端下载：<a href="${esc(r.download_url)}" target="_blank" rel="noopener">${esc(r.download_url)}</a></div>`;
      $$('#cg-out [data-copy]').forEach((b) => b.onclick = () => {
        const code = b.closest('.codeblock-wrap').querySelector('pre').textContent;
        navigator.clipboard.writeText(code).then(() => toast('已复制'));
      });
    } catch (e) { toast(e.message, true); }
  };
}

// ------------------------------------------------------------------ settings
async function viewSettings() {
  const [st, oidc, tokens] = await Promise.all([
    api('/admin/api/settings'), api('/admin/api/oidc'), api('/admin/api/api-tokens'),
  ]);
  const ldap = st.ldap || {};
  const oidcRows = oidc.map((p) => `
    <tr><td>${p.id}</td><td><b>${esc(p.name)}</b></td><td class="mono" style="font-size:12px">${esc(p.issuer)}</td>
    <td>${esc(p.client_id)}</td><td>${p.enabled ? '<span class="badge green">启用</span>' : '<span class="badge">停用</span>'}</td>
    <td class="ops"><button class="btn small" data-oact="edit" data-id="${p.id}">编辑</button><button class="btn small danger" data-oact="del" data-id="${p.id}">删除</button></td></tr>`).join('');
  const tokRows = tokens.map((t) => `
    <tr><td>${t.id}</td><td>${esc(t.name)}</td><td class="muted" style="font-size:12px">${fmtTime(t.created_at)}</td>
    <td class="muted" style="font-size:12px">${t.last_used_at ? fmtTime(t.last_used_at) : '从未使用'}</td>
    <td class="ops"><button class="btn small danger" data-tact="del" data-id="${t.id}">删除</button></td></tr>`).join('');
  $('#main').innerHTML = `
    <h2 class="page-title">设置</h2>
    <div class="card" style="max-width:720px">
      <div class="sec-title" style="margin-top:0">基础设置</div>
      <div class="form-row2">
        <div class="form-row"><label>站点名称</label><input type="text" id="st-site" value="${esc(st.site_name)}"></div>
        <div class="form-row"><label>API 基础地址（OIDC 回调等使用，如 http://host:21114）</label><input type="text" id="st-api" value="${esc(st.api_base_url)}"></div>
      </div>
      <div class="form-row"><label>每个地址簿最大联系人数（0 = 不限制）</label><input type="number" id="st-max" value="${esc(st.max_peer_one_ab || 0)}" style="width:140px"></div>
      <button class="btn primary" id="st-save">保存设置</button>
    </div>

    <div class="card" style="margin-top:16px;max-width:860px">
      <div class="sec-title" style="margin-top:0">OIDC 单点登录</div>
      <table><thead><tr><th>ID</th><th>名称</th><th>Issuer</th><th>Client ID</th><th>状态</th><th>操作</th></tr></thead>
      <tbody>${oidcRows || '<tr><td colspan="6" class="empty">未配置 OIDC 提供方</td></tr>'}</tbody></table>
      <button class="btn" id="o-new" style="margin-top:10px">+ 添加提供方</button>
    </div>

    <div class="card" style="margin-top:16px;max-width:720px">
      <div class="sec-title" style="margin-top:0">LDAP 登录</div>
      <div class="form-row"><label class="chk"><input type="checkbox" id="ld-en" ${ldap.enabled ? 'checked' : ''}> 启用 LDAP 认证（本地不存在的账号尝试 LDAP 登录并自动创建）</label></div>
      <div class="form-row2">
        <div class="form-row"><label>LDAP 地址</label><input type="text" id="ld-url" value="${esc(ldap.url || '')}" placeholder="ldap://192.168.1.10:389"></div>
        <div class="form-row"><label>Base DN</label><input type="text" id="ld-base" value="${esc(ldap.base_dn || '')}" placeholder="dc=example,dc=com"></div>
      </div>
      <div class="form-row2">
        <div class="form-row"><label>Bind DN（服务账号）</label><input type="text" id="ld-bind" value="${esc(ldap.bind_dn || '')}"></div>
        <div class="form-row"><label>Bind 密码</label><input type="password" id="ld-pass" value="${esc(ldap.bind_password || '')}"></div>
      </div>
      <div class="form-row2">
        <div class="form-row"><label>用户过滤器（{}为用户名占位）</label><input type="text" id="ld-filter" value="${esc(ldap.user_filter || '(&(objectClass=person)(uid={}))')}"></div>
        <div class="form-row"><label>邮箱属性</label><input type="text" id="ld-mail" value="${esc(ldap.attr_email || 'mail')}"></div>
      </div>
      <div class="form-row"><label>显示名属性</label><input type="text" id="ld-disp" value="${esc(ldap.attr_display || 'cn')}"></div>
      <button class="btn primary" id="ld-save">保存 LDAP</button>
    </div>

    <div class="card" style="margin-top:16px;max-width:860px">
      <div class="sec-title" style="margin-top:0">API 令牌（部署 / 分配设备用）</div>
      <table><thead><tr><th>ID</th><th>名称</th><th>创建时间</th><th>最近使用</th><th>操作</th></tr></thead>
      <tbody>${tokRows || '<tr><td colspan="5" class="empty">暂无令牌</td></tr>'}</tbody></table>
      <div class="toolbar" style="margin-top:10px"><input class="inp" id="tk-name" placeholder="令牌名称，如 deploy" style="width:220px"><button class="btn primary" id="tk-new">生成令牌</button></div>
      <div class="muted" style="font-size:12px">用法：<span class="mono">rustdesk --deploy --token &lt;令牌&gt;</span> · <span class="mono">rustdesk --assign --token &lt;令牌&gt; --user_name alice --device_group_name 办公</span></div>
    </div>`;

  $('#st-save').onclick = async () => {
    try { await api('/admin/api/settings', 'PUT', { site_name: $('#st-site').value, api_base_url: $('#st-api').value, max_peer_one_ab: Number($('#st-max').value) || 0 }); toast('已保存'); }
    catch (e) { toast(e.message, true); }
  };
  $('#o-new').onclick = () => editOidc(null);
  $$('[data-oact]').forEach((b) => b.addEventListener('click', async () => {
    const id = Number(b.dataset.id);
    if (b.dataset.oact === 'edit') editOidc(oidc.find((x) => x.id === id));
    if (b.dataset.oact === 'del') { if (confirm('删除该 OIDC 提供方？')) { await api(`/admin/api/oidc/${id}`, 'DELETE'); toast('已删除'); viewSettings(); } }
  }));
  $('#ld-save').onclick = async () => {
    try {
      await api('/admin/api/settings', 'PUT', { ldap: {
        enabled: $('#ld-en').checked, url: $('#ld-url').value.trim(), base_dn: $('#ld-base').value.trim(),
        bind_dn: $('#ld-bind').value.trim(), bind_password: $('#ld-pass').value, user_filter: $('#ld-filter').value,
        attr_email: $('#ld-mail').value.trim(), attr_display: $('#ld-disp').value.trim(), attr_name: 'uid',
      } });
      toast('LDAP 设置已保存');
    } catch (e) { toast(e.message, true); }
  };
  $('#tk-new').onclick = async () => {
    try {
      const r = await api('/admin/api/api-tokens', 'POST', { name: $('#tk-name').value.trim() || 'token' });
      openModal('API 令牌（只显示这一次）', `<div class="form-row"><label>令牌</label><textarea readonly id="tk-val">${esc(r.token)}</textarea></div>
        <div class="muted">请立即复制保存。</div>`, `<button class="btn primary" id="tk-copy">复制</button>`);
      $('#tk-copy').onclick = () => { navigator.clipboard.writeText(r.token).then(() => toast('已复制')); };
      $('#modal-close').onclick = () => { closeModal(); viewSettings(); };
    } catch (e) { toast(e.message, true); }
  };
  $$('[data-tact]').forEach((b) => b.addEventListener('click', async () => {
    if (confirm('删除该令牌？')) { await api(`/admin/api/api-tokens/${b.dataset.id}`, 'DELETE'); toast('已删除'); viewSettings(); }
  }));
}

function editOidc(p) {
  const isNew = !p;
  p = p || { name: '', issuer: '', client_id: '', client_secret: '', scopes: 'openid profile email', enabled: true };
  openModal(isNew ? '添加 OIDC 提供方' : '编辑 OIDC 提供方', `
    <div class="form-row"><label>名称（客户端登录按钮显示，如 azure/github/okta/custom）*</label><input type="text" id="oe-name" value="${esc(p.name)}"></div>
    <div class="form-row"><label>Issuer（OIDC Discovery 地址前缀）*</label><input type="text" id="oe-issuer" value="${esc(p.issuer)}" placeholder="https://accounts.example.com"></div>
    <div class="form-row"><label>Client ID</label><input type="text" id="oe-cid" value="${esc(p.client_id)}"></div>
    <div class="form-row"><label>Client Secret</label><input type="text" id="oe-sec" value="${esc(p.client_secret)}"></div>
    <div class="form-row"><label>Scopes</label><input type="text" id="oe-scopes" value="${esc(p.scopes)}"></div>
    <div class="form-row"><label class="chk"><input type="checkbox" id="oe-en" ${p.enabled ? 'checked' : ''}> 启用</label></div>`,
    `<button class="btn" onclick="closeModal()">取消</button><button class="btn primary" id="oe-save">保存</button>`);
  $('#oe-save').onclick = async () => {
    try {
      const body = { name: $('#oe-name').value.trim(), issuer: $('#oe-issuer').value.trim(), client_id: $('#oe-cid').value.trim(), client_secret: $('#oe-sec').value, scopes: $('#oe-scopes').value.trim(), enabled: $('#oe-en').checked };
      if (isNew) await api('/admin/api/oidc', 'POST', body);
      else await api(`/admin/api/oidc/${p.id}`, 'PUT', body);
      closeModal(); toast('已保存'); viewSettings();
    } catch (e) { toast(e.message, true); }
  };
}

// ------------------------------------------------------------------ boot
const VIEWS = {
  dashboard: viewDashboard, devices: viewDevices, users: viewUsers, groups: viewGroups,
  strategies: viewStrategies, addressbook: viewAddressbook, audits: viewAudits,
  records: viewRecords, clientgen: viewClientGen, settings: viewSettings,
};

function boot() {
  $$('#nav a').forEach((a) => a.addEventListener('click', () => { if (a.dataset.view === 'addressbook') currentAb = null; navigate(a.dataset.view); }));
  $('#login-btn').onclick = async () => {
    $('#login-msg').textContent = '';
    try { await submitLogin($('#login-user').value.trim(), $('#login-pass').value); }
    catch (e) { $('#login-msg').textContent = e.message; }
  };
  $('#login-pass').addEventListener('keydown', (e) => { if (e.key === 'Enter') $('#login-btn').click(); });
  $('#login-user').addEventListener('keydown', (e) => { if (e.key === 'Enter') $('#login-pass').focus(); });
  $('#logout-btn').onclick = async () => {
    try { await api('/api/logout', 'POST', {}); } catch (e) { }
    S.token = ''; S.user = null; localStorage.removeItem('rdpro_token');
    showLogin('');
  };
  $('#modal-close').onclick = closeModal;
  $('#modal').addEventListener('mousedown', (e) => { if (e.target.id === 'modal') closeModal(); });
  if (S.token) {
    afterLogin(S.token).catch(() => showLogin(''));
  } else {
    showLogin('');
  }
}
boot();
