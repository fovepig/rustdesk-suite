/* First-login password dialog.
 *
 * The server ships with a default administrator account (admin / test1234). After the
 * first login it flags the account (must_change_password) and blocks the console APIs;
 * this script (injected into the console index.html) shows a blocking dialog that sets a
 * new password (the username can optionally be changed as well).
 */
(function () {
  var TOKEN_KEY = 'access_token';
  var busy = false;
  var done = false;
  var modalEl = null;

  function getToken() {
    try {
      return localStorage.getItem(TOKEN_KEY) || sessionStorage.getItem(TOKEN_KEY) || localStorage.getItem('rdpro_token') || '';
    } catch (e) {
      return '';
    }
  }

  function el(tag, css, text) {
    var e = document.createElement(tag);
    if (css) e.style.cssText = css;
    if (text != null) e.textContent = text;
    return e;
  }

  var INPUT_CSS =
    'width:100%;height:38px;border:1px solid #d9d9d9;border-radius:6px;padding:0 10px;' +
    'font-size:14px;box-sizing:border-box;outline:none;margin-bottom:14px;';
  var LABEL_CSS = 'font-size:13px;color:#555;margin:0 0 6px;display:block;';

  function field(labelText, type, value, placeholder) {
    var wrap = el('div', '');
    wrap.appendChild(el('label', LABEL_CSS, labelText));
    var input = el('input', INPUT_CSS);
    input.type = type;
    if (value) input.value = value;
    if (placeholder) input.placeholder = placeholder;
    wrap.appendChild(input);
    return { wrap: wrap, input: input };
  }

  function showModal(username) {
    if (modalEl) return;
    done = false;

    modalEl = el(
      'div',
      'position:fixed;inset:0;z-index:2147483000;background:rgba(0,0,0,.45);' +
        'display:flex;align-items:center;justify-content:center;' +
        'font-family:-apple-system,BlinkMacSystemFont,"Segoe UI","PingFang SC","Microsoft YaHei",sans-serif;'
    );
    var card = el(
      'div',
      'width:420px;max-width:92vw;background:#fff;border-radius:10px;' +
        'box-shadow:0 12px 40px rgba(0,0,0,.28);padding:24px 28px 20px;box-sizing:border-box;'
    );
    card.appendChild(el('div', 'font-size:18px;font-weight:600;color:#1f1f1f;margin-bottom:6px;', '首次登录：请修改默认密码'));
    card.appendChild(
      el('div', 'font-size:13px;color:#8c8c8c;margin-bottom:18px;line-height:1.6;',
        '检测到正在使用默认账号密码。为了账户安全，请设置新密码（用户名可选择一并修改）。')
    );

    var form = document.createElement('form');
    var fUser = field('用户名（可选修改）', 'text', username || 'admin', '');
    var fPass = field('新密码', 'password', '', '至少 8 位，不能是默认密码');
    var fConfirm = field('确认新密码', 'password', '', '再次输入新密码');
    form.appendChild(fUser.wrap);
    form.appendChild(fPass.wrap);
    form.appendChild(fConfirm.wrap);

    var errBox = el('div', 'font-size:13px;color:#ff4d4f;min-height:20px;margin-bottom:8px;', '');
    form.appendChild(errBox);

    var btn = el(
      'button',
      'width:100%;height:40px;border:none;border-radius:6px;background:#1677ff;color:#fff;' +
        'font-size:15px;cursor:pointer;margin-top:2px;',
      '保存并进入控制台'
    );
    btn.type = 'submit';
    form.appendChild(btn);
    card.appendChild(form);
    modalEl.appendChild(card);
    document.body.appendChild(modalEl);

    function subm(ev) {
      if (ev && ev.preventDefault) ev.preventDefault();
      var username2 = (fUser.input.value || '').trim();
      var pw = fPass.input.value || '';
      var cf = fConfirm.input.value || '';
      errBox.textContent = '';
      if (pw.length < 8) {
        errBox.textContent = '新密码至少 8 位';
        return;
      }
      if (pw === 'test1234') {
        errBox.textContent = '新密码不能使用默认密码';
        return;
      }
      if (pw !== cf) {
        errBox.textContent = '两次输入的密码不一致';
        return;
      }
      var token = getToken();
      btn.disabled = true;
      btn.style.opacity = '0.7';
      fetch('/api/account/change-credentials', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', Authorization: 'Bearer ' + token },
        body: JSON.stringify({ username: username2, password: pw, confirm_password: cf }),
      })
        .then(function (r) {
          return r.json().catch(function () { return {}; }).then(function (d) { return { ok: r.ok, data: d }; });
        })
        .then(function (res) {
          if (res.ok && res.data && res.data.ok) {
            done = true;
            if (modalEl && modalEl.parentNode) modalEl.parentNode.removeChild(modalEl);
            modalEl = null;
            window.location.reload();
          } else {
            errBox.textContent = (res.data && res.data.error) || '保存失败，请重试';
            btn.disabled = false;
            btn.style.opacity = '1';
          }
        })
        .catch(function () {
          errBox.textContent = '网络错误，请重试';
          btn.disabled = false;
          btn.style.opacity = '1';
        });
    }
    form.addEventListener('submit', subm);
    fPass.input.focus();
  }

  function check() {
    if (busy || done || modalEl) return;
    var token = getToken();
    if (!token) return;
    busy = true;
    fetch('/api/account/password-state', { headers: { Authorization: 'Bearer ' + token } })
      .then(function (r) { return r.ok ? r.json() : null; })
      .then(function (d) {
        busy = false;
        if (d && d.must_change) showModal(d.username || '');
      })
      .catch(function () { busy = false; });
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', check);
  } else {
    check();
  }
  setInterval(check, 1200);
})();
