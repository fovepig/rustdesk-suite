#!/usr/bin/env python3
"""End-to-end smoke test for rustdesk-pro. Run against a live server:
   python3 smoke_test.py http://127.0.0.1:21114
Covers the unmodified-client contract (login/currentUser/AB/sysinfo/heartbeat/audit/deploy/...)
and the admin console API. Exits non-zero on first failure."""
import json
import sys
import urllib.request
import urllib.error

BASE = sys.argv[1].rstrip("/") if len(sys.argv) > 1 else "http://127.0.0.1:21114"
TOKEN = None
ID = "123456789"
UUID = "dXVpZC1zbW9rZQ=="
FAILS = []


def req(method, path, body=None, token=None, raw=False, expect=200, headers=None):
    url = BASE + path
    data = None
    hdrs = dict(headers or {})
    if body is not None:
        data = body if isinstance(body, bytes) else json.dumps(body).encode()
        hdrs["Content-Type"] = "application/json"
    if token:
        hdrs["Authorization"] = "Bearer " + token
    r = urllib.request.Request(url, data=data, headers=hdrs, method=method)
    try:
        resp = urllib.request.urlopen(r, timeout=15)
        code = resp.status
        text = resp.read().decode("utf-8", "replace")
    except urllib.error.HTTPError as e:
        code = e.code
        text = e.read().decode("utf-8", "replace")
    if code != expect:
        FAILS.append(f"{method} {path}: expected {expect}, got {code}: {text[:200]}")
    try:
        return code, (json.loads(text) if text.strip() else text)
    except Exception:
        return code, text


def check(name, cond, extra=""):
    if cond:
        print(f"  ok   {name}")
    else:
        FAILS.append(name + (" " + str(extra)[:200] if extra else ""))
        print(f"  FAIL {name} {str(extra)[:200]}")


def main():
    global TOKEN
    print("== login-options / login")
    _, opts = req("GET", "/api/login-options")
    check("login-options is array", isinstance(opts, list))

    _, r = req("POST", "/api/login", {"username": "admin", "password": "wrong", "id": ID, "uuid": UUID, "type": "account"}, expect=400)
    check("wrong password -> error", isinstance(r, dict) and "error" in r)

    _, r = req("POST", "/api/login", {"username": "admin", "password": "test1234", "id": ID, "uuid": UUID,
                                       "autoLogin": True, "type": "account",
                                       "deviceInfo": {"os": "linux", "type": "client", "name": "smoke"}})
    check("login access_token", isinstance(r, dict) and r.get("type") == "access_token" and r.get("access_token"), r)
    TOKEN = r.get("access_token", "")
    check("user payload shape", r.get("user", {}).get("name") == "admin" and "info" in r.get("user", {}))

    # Default admin account: the first login forces a password change; console APIs
    # are blocked until the password has been changed.
    code, body = req("GET", "/api/user-list", token=TOKEN, expect=403)
    check("default password blocks console APIs", code == 403 and "default password" in json.dumps(body), body)
    code, body = req("POST", "/api/account/change-credentials",
                     {"password": "SmokeAdmin#2027", "confirm_password": "SmokeAdmin#2027"}, token=TOKEN)
    check("change default password", code == 200 and isinstance(body, dict) and body.get("ok") is True, body)
    _, ul = req("GET", "/api/user-list?current=1&pageSize=5", token=TOKEN)
    check("console APIs open after password change", isinstance(ul, dict) and ul.get("total", 0) >= 1, ul)

    _, me = req("POST", "/api/currentUser", {}, token=TOKEN)
    check("currentUser", me.get("name") == "admin" and me.get("is_admin") is True, me)
    code, _ = req("POST", "/api/currentUser", {}, token="badtoken", expect=401)
    check("currentUser invalid token -> 401", code == 401)

    print("== address book (multi)")
    _, p = req("POST", "/api/ab/personal", "", token=TOKEN)
    pg = p.get("guid", "")
    check("personal guid", bool(pg), p)
    _, s = req("POST", "/api/ab/settings", "", token=TOKEN)
    check("ab settings", "max_peer_one_ab" in s, s)
    _, sp = req("POST", "/api/ab/shared/profiles?current=1&pageSize=100", "", token=TOKEN)
    check("shared profiles paged", isinstance(sp, dict) and "total" in sp and "data" in sp, sp)

    code, body = req("POST", f"/api/ab/peer/add/{pg}", {"id": "222222222", "alias": "box", "tags": ["lab"], "note": "n1"}, token=TOKEN)
    check("peer add -> 200 empty body", code == 200 and body == "", body)
    code, body = req("POST", f"/api/ab/peer/add/{pg}", {"id": "222222222"}, token=TOKEN, expect=400)
    check("peer add duplicate -> error", code == 400 and isinstance(body, dict))

    code, body = req("PUT", f"/api/ab/peer/update/{pg}", {"id": "222222222", "alias": "box2", "username": "u1"}, token=TOKEN)
    check("peer update -> empty", code == 200 and body == "", body)
    _, peers = req("POST", f"/api/ab/peers?current=1&pageSize=100&ab={pg}", "", token=TOKEN)
    pe = (peers.get("data") or [{}])[0]
    check("peer json fields", pe.get("id") == "222222222" and pe.get("alias") == "box2" and pe.get("username") == "u1"
          and pe.get("forceAlwaysRelay") in ("false", "true") and isinstance(pe.get("tags"), list) and "hash" in pe, pe)

    code, body = req("POST", f"/api/ab/tag/add/{pg}", {"name": "lab", "color": 0xFF2196F3}, token=TOKEN)
    check("tag add -> empty", code == 200 and body == "", body)
    _, tags = req("POST", f"/api/ab/tags/{pg}", "", token=TOKEN)
    check("tags is array with int color", isinstance(tags, list) and tags and isinstance(tags[0].get("color"), int), tags)
    code, _ = req("PUT", f"/api/ab/tag/rename/{pg}", {"old": "lab", "new": "prod"}, token=TOKEN)
    check("tag rename", code == 200)
    code, _ = req("PUT", f"/api/ab/tag/update/{pg}", {"name": "prod", "color": 123}, token=TOKEN)
    check("tag update", code == 200)
    _, peers = req("POST", f"/api/ab/peers?current=1&pageSize=100&ab={pg}", "", token=TOKEN)
    check("tag rename propagated to peer", (peers.get("data") or [{}])[0].get("tags") == ["prod"], peers)
    code, _ = req("DELETE", f"/api/ab/tag/{pg}", ["prod"], token=TOKEN)
    check("tag delete", code == 200)
    code, _ = req("DELETE", f"/api/ab/peer/{pg}", ["222222222"], token=TOKEN)
    check("peer delete", code == 200)
    _, peers = req("POST", f"/api/ab/peers?ab={pg}", "", token=TOKEN)
    check("peers empty after delete", peers.get("total") == 0, peers)

    print("== legacy address book")
    _, lg = req("GET", "/api/ab", token=TOKEN)
    check("legacy ab get shape", isinstance(lg, dict) and isinstance(lg.get("data"), str), lg)
    inner = json.loads(lg.get("data"))
    check("legacy inner has tags/peers/tag_colors", "tags" in inner and "peers" in inner and isinstance(inner.get("tag_colors"), str))
    _, lg2 = req("POST", "/api/ab/get", {}, token=TOKEN)
    check("legacy ab/get post", isinstance(lg2, dict) and "data" in lg2)
    _, lp = req("POST", "/api/ab", {"data": json.dumps({"tags": ["t1"], "peers": [{"id": "333333333", "alias": "legacy", "tags": ["t1"], "hash": "h"}], "tag_colors": json.dumps({"t1": 42})})}, token=TOKEN)
    _, peers = req("POST", f"/api/ab/peers?ab={pg}", "", token=TOKEN)
    check("legacy push applied", peers.get("total") == 1 and peers["data"][0]["id"] == "333333333", peers)

    print("== sysinfo / heartbeat / strategy")
    code, body = req("POST", "/api/sysinfo", {"id": ID, "uuid": UUID, "username": "alice", "hostname": "PC-1", "os": "Linux / Ubuntu 26.04", "version": "1.5.5", "cpu": "x", "memory": "1GB"})
    check("sysinfo -> SYSINFO_UPDATED exact", body == "SYSINFO_UPDATED", body)
    _, hb = req("POST", "/api/heartbeat", {"id": ID, "uuid": UUID, "ver": 1005005, "conns": [], "modified_at": 0})
    check("heartbeat returns object", isinstance(hb, dict), hb)

    print("== admin: user/group/strategy/audit")
    _, u = req("POST", "/admin/api/users", {"name": "bob", "password": "bobpass", "email": "b@x.c", "display_name": "Bob"}, token=TOKEN)
    check("create user", u.get("ok") is True, u)
    bob_id = u.get("id")
    _, st = req("POST", "/admin/api/strategies", {"name": "strict", "config_options": {"enable-clipboard": "N", "enable-file-transfer": "N"}}, token=TOKEN)
    check("create strategy", st.get("ok") is True, st)
    _, g = req("POST", "/admin/api/device-groups", {"name": "office"}, token=TOKEN)
    check("create group", g.get("ok") is True, g)
    _, _ = req("PUT", f"/admin/api/users/{bob_id}", {"strategy_id": st.get("id")}, token=TOKEN)
    _, _ = req("PUT", f"/admin/api/devices/{ID}", {"user_id": bob_id, "device_group_id": g.get("id")}, token=TOKEN)
    _, hb = req("POST", "/api/heartbeat", {"id": ID, "uuid": UUID, "ver": 1, "conns": [7], "modified_at": 0})
    check("heartbeat pushes strategy", isinstance(hb.get("strategy"), dict) and hb["strategy"]["config_options"].get("enable-clipboard") == "N" and "modified_at" in hb, hb)
    _, hb2 = req("POST", "/api/heartbeat", {"id": ID, "uuid": UUID, "ver": 1, "conns": [7], "modified_at": hb.get("modified_at", 0)})
    check("heartbeat strategy not re-sent when up to date", "strategy" not in hb2, hb2)

    # disconnect action
    _, act = req("POST", f"/admin/api/devices/{ID}/action", {"action": "disconnect"}, token=TOKEN)
    check("disconnect queued", act.get("queued") == [7], act)
    _, hb3 = req("POST", "/api/heartbeat", {"id": ID, "uuid": UUID, "ver": 1, "conns": [7], "modified_at": hb.get("modified_at", 0)})
    check("heartbeat delivers disconnect", hb3.get("disconnect") == [7], hb3)

    # audit flow
    code, body = req("POST", "/api/audit/conn", {"id": ID, "uuid": UUID, "conn_id": 7, "session_id": 555, "nonce": "n-1", "action": "new", "ip": "1.2.3.4"})
    check("audit conn new -> empty 200", code == 200 and body == "", body)
    code, body = req("POST", "/api/audit/conn", {"id": ID, "uuid": UUID, "conn_id": 7, "session_id": 555, "nonce": "n-1", "action": "new", "ip": "1.2.3.4"})
    check("audit dedupe nonce", code == 200 and body == "")
    req("POST", "/api/audit/conn", {"id": ID, "uuid": UUID, "conn_id": 7, "session_id": 555, "peer": [ID, "Bob"], "type": 0, "primary_auth": 3})
    _, actg = req("GET", f"/api/audit/conn/active?id={ID}&session_id=555&conn_type=0", token=TOKEN)
    check("audit active returns guid string", isinstance(actg, str) and len(actg) > 8, actg)
    code, _ = req("PUT", "/api/audit", {"guid": actg, "note": "hello note"}, token=TOKEN)
    check("audit note update", code == 200)
    code, body = req("POST", "/api/audit/file", {"id": ID, "uuid": UUID, "peer_id": ID, "conn_id": 1, "type": 0, "path": "/tmp", "is_file": False, "info": json.dumps({"ip": "1.2.3.4", "name": "Bob", "num": 1, "files": [["a.txt", 10]]}), "nonce": "nf-1"})
    check("audit file -> empty", code == 200 and body == "")
    code, body = req("POST", "/api/audit/alarm", {"id": ID, "uuid": UUID, "typ": 1, "info": "{}", "conn_id": 1, "nonce": "na-1"})
    check("audit alarm -> empty", code == 200 and body == "")
    req("POST", "/api/audit/conn", {"id": ID, "uuid": UUID, "conn_id": 7, "session_id": 555, "nonce": "n-close", "action": "close"})
    _, actg2 = req("GET", f"/api/audit/conn/active?id={ID}&session_id=555&conn_type=0", token=TOKEN)
    check("audit active null after close", actg2 is None, actg2)
    _, al = req("GET", "/api/audit/conn?current=1&pageSize=10", token=TOKEN)
    check("audit list", isinstance(al, dict) and al.get("total", 0) >= 1, al)

    print("== accessible panel (client Bearer)")
    _, boblogin = req("POST", "/api/login", {"username": "bob", "password": "bobpass", "id": "999999999", "uuid": "Ym9i", "type": "account"})
    bob_tok = boblogin.get("access_token")
    check("bob login", bool(bob_tok), boblogin)
    _, us = req("GET", "/api/users?current=1&pageSize=100&accessible=&status=1", token=bob_tok)
    check("bob sees only self in /api/users", us.get("total") == 1 and us["data"][0]["name"] == "bob", us)
    _, ps = req("GET", "/api/peers?current=1&pageSize=100&accessible=&status=1", token=bob_tok)
    pd = ps.get("data") or [{}]
    by_id = {x["id"]: x for x in ps.get("data", [])}
    d1 = by_id.get(ID, {})
    check("bob sees own device in /api/peers", ID in by_id and d1.get("user_name") == "bob"
          and d1.get("info", {}).get("device_name") == "PC-1" and d1.get("device_group_name") == "office", ps)
    _, dg = req("GET", "/api/device-group/accessible?current=1&pageSize=100", token=bob_tok)
    check("bob device-group/accessible", dg.get("total") == 1 and dg["data"][0]["name"] == "office", dg)

    print("== shared address book")
    _, prof = req("POST", "/admin/api/ab-profiles", {"name": "Team AB", "owner_id": bob_id, "note": "shared"}, token=TOKEN)
    check("create profile", prof.get("ok") is True, prof)
    pg2 = prof.get("guid")
    _, gr = req("POST", f"/admin/api/ab-profiles/{pg2}/grants", {"user_id": bob_id, "rule": 2}, token=TOKEN)
    check("grant", gr.get("ok") is True, gr)
    _, sp = req("POST", "/api/ab/shared/profiles?current=1&pageSize=100", "", token=bob_tok)
    check("bob lists shared profile", sp.get("total") == 1 and sp["data"][0]["name"] == "Team AB" and sp["data"][0]["rule"] == 3, sp)
    code, body = req("DELETE", f"/api/ab/peer/{pg2}", ["x"], token=bob_tok, expect=200)
    check("shared ab peer delete allowed (owner=full)", code == 200)

    print("== deploy / cli / api token")
    _, tok = req("POST", "/admin/api/api-tokens", {"name": "deploy"}, token=TOKEN)
    api_tok = tok.get("token", "")
    check("api token created", api_tok.startswith("rdpro_"), tok)
    _, dep = req("POST", "/api/devices/deploy", {"id": "777777777", "uuid": "dT", "pk": "cGs="}, token=api_tok)
    check("deploy OK", dep.get("result") == "OK", dep)
    _, dep2 = req("POST", "/api/devices/deploy", {"id": "777777777", "uuid": "other-uuid", "pk": "x"}, token=api_tok)
    check("deploy ID_TAKEN on uuid mismatch", dep2.get("result") == "ID_TAKEN", dep2)
    code, body = req("POST", "/api/devices/cli", {"id": "777777777", "uuid": "dT", "user_name": "bob", "device_group_name": "branch",
                                                   "note": "assigned", "address_book_name": "Team AB", "address_book_tag": "vip", "address_book_alias": "srv1"}, token=api_tok)
    check("cli assign empty body", code == 200 and body == "", body)
    _, dev = req("GET", "/admin/api/devices/777777777", token=TOKEN)
    check("cli applied user/group/note", dev.get("user_name") == "bob" and dev.get("device_group_name") == "branch" and dev.get("note") == "assigned", dev)

    print("== records")
    code, body = req("POST", "/api/record?type=new&file=incoming_123_2026.mp4", b"")
    check("record new", code == 200 and isinstance(body, dict), body)
    code, body = req("POST", "/api/record?type=part&file=incoming_123_2026.mp4&offset=0&length=5", b"hello")
    check("record part", code == 200 and isinstance(body, dict), body)
    code, body = req("POST", "/api/record?type=tail&file=incoming_123_2026.mp4&offset=0&length=5", b"hello")
    check("record tail", code == 200 and isinstance(body, dict), body)
    _, recs = req("GET", "/admin/api/records", token=TOKEN)
    check("record listed", isinstance(recs, list) and any(x["name"] == "incoming_123_2026.mp4" for x in recs), recs)
    code, body = req("POST", "/api/record?type=remove&file=incoming_123_2026.mp4", b"")
    check("record remove", code == 200)

    print("== tfa login flow")
    _, tfa = req("POST", f"/admin/api/users/{bob_id}/tfa", {"enable": True}, token=TOKEN)
    check("tfa enabled + secret", tfa.get("enabled") is True and len(tfa.get("secret", "")) >= 16, tfa)
    _, l2 = req("POST", "/api/login", {"username": "bob", "password": "bobpass", "id": "999999999", "uuid": "Ym9i", "type": "account"})
    check("login returns tfa_check", l2.get("type") == "email_check" and l2.get("tfa_type") == "tfa_check" and l2.get("secret"), l2)
    # compute totp from secret using server-side helper is not accessible; do it in python (RFC 6238)
    import base64, hashlib, hmac, struct, time
    sec = base64.b32decode(tfa["secret"] + "=" * ((8 - len(tfa["secret"]) % 8) % 8))
    counter = int(time.time()) // 30
    h = hmac.new(sec, struct.pack(">Q", counter), hashlib.sha1).digest()
    o = h[19] & 0x0F
    code6 = "%06d" % ((struct.unpack(">I", h[o:o + 4])[0] & 0x7FFFFFFF) % 1000000)
    _, l3 = req("POST", "/api/login", {"username": "bob", "type": "email_code", "tfaCode": code6, "secret": l2["secret"], "id": "999999999", "uuid": "Ym9i"})
    check("tfa step 2 -> access_token", l3.get("type") == "access_token" and l3.get("access_token"), l3)

    print("== settings / oidc / overview")
    _, sv = req("PUT", "/admin/api/settings", {"site_name": "S", "api_base_url": "http://example:21114", "ldap": {"enabled": False, "url": "ldap://x", "bind_password": "secret1"}}, token=TOKEN)
    _, sg = req("GET", "/admin/api/settings", token=TOKEN)
    check("settings roundtrip + ldap masked", sg.get("site_name") == "S" and sg["ldap"].get("bind_password") == "********", sg)
    _, oc = req("POST", "/admin/api/oidc", {"name": "testop", "issuer": "https://issuer.example", "client_id": "cid", "client_secret": "cs"}, token=TOKEN)
    check("oidc create", oc.get("ok") is True, oc)
    _, opts = req("GET", "/api/login-options")
    check("login-options lists oidc (common-oidc form)", any(isinstance(x, str) and x.startswith("common-oidc/") and "testop" in x for x in opts), opts)
    _, ov = req("GET", "/admin/api/overview", token=TOKEN)
    check("overview", ov.get("devices_total", 0) >= 2 and ov.get("users_total", 0) >= 2, ov)
    _, cg = req("POST", "/admin/api/client-gen", {"server": "rd.example.com", "key": "PUBKEY"}, token=TOKEN)
    check("client-gen scripts", "custom-rendezvous-server = 'rd.example.com'" in cg.get("config_toml", "") and "RustDesk2.toml" in cg.get("windows_ps1", ""), cg)

    print("== non-admin cannot use admin api")
    code, _ = req("GET", "/admin/api/overview", token=bob_tok, expect=403)
    check("non-admin 403", code == 403)

    print("== roles / scopes")
    _, r1 = req("POST", "/admin/api/roles", {"name": "dev-ops", "kind": "admin", "permissions": {"scopes": ["devices"]}}, token=TOKEN)
    check("create admin role", r1.get("ok") is True, r1)
    admin_role_id = r1.get("id")
    _, op = req("POST", "/admin/api/users", {"name": "op1", "password": "oppass1", "admin_role_id": admin_role_id}, token=TOKEN)
    check("create operator user with role", op.get("ok") is True, op)
    _, opl = req("POST", "/api/login", {"username": "op1", "password": "oppass1", "id": "111222333", "uuid": "b3Ax", "type": "account"})
    op_tok = opl.get("access_token")
    check("operator login", bool(op_tok), opl)
    _, opme = req("GET", "/admin/api/me", token=op_tok)
    check("operator scopes = devices", opme.get("scopes") == ["devices"] and opme.get("is_admin") is False, opme)
    code, _ = req("GET", "/admin/api/devices", token=op_tok, expect=200)
    check("operator can list devices", code == 200)
    code, _ = req("GET", "/admin/api/users", token=op_tok, expect=403)
    check("operator denied /admin/api/users", code == 403)
    code, _ = req("GET", "/admin/api/roles", token=op_tok, expect=403)
    check("operator denied /admin/api/roles", code == 403)
    _, _ = req("POST", "/admin/api/users", {"name": "noperm", "password": "x123456"}, token=op_tok, expect=403)
    code, _ = req("GET", "/api/users?current=1&pageSize=100&accessible=&status=1", token=op_tok, expect=200)
    check("operator has devices scope on client accessible api", code == 200)

    print("== internal hbbs gateway")
    _, r = req("POST", "/api/internal/hbbs/check", {"op": "register_pk", "id": "888888888", "uuid": "dTg4", "old_id": ""})
    check("register_pk accept + auto-create device", r.get("result") == "ok", r)
    _, dv = req("GET", "/admin/api/devices/888888888", token=TOKEN)
    check("device visible after register", dv.get("id") == "888888888", dv)

    _, _ = req("PUT", "/admin/api/settings", {"deployment_required": True}, token=TOKEN)
    _, r = req("POST", "/api/internal/hbbs/check", {"op": "register_pk", "id": "888888888", "uuid": "dTg4", "old_id": ""})
    check("deployment_required blocks undeployed device", r.get("result") == "not_deployed", r)
    _, r = req("POST", "/api/internal/hbbs/check", {"op": "register_pk", "id": "987654321", "uuid": "bmV3", "old_id": ""})
    check("deployment_required blocks new device", r.get("result") == "not_deployed", r)
    _, tok2 = req("POST", "/admin/api/api-tokens", {"name": "deploy2"}, token=TOKEN)
    _, dep = req("POST", "/api/devices/deploy", {"id": "987654321", "uuid": "bmV3", "pk": "cGs="}, token=tok2.get("token"))
    check("deploy then ok", dep.get("result") == "OK", dep)
    _, r = req("POST", "/api/internal/hbbs/check", {"op": "register_pk", "id": "987654321", "uuid": "bmV3", "old_id": ""})
    check("deployed device registers", r.get("result") == "ok", r)
    _, _ = req("PUT", "/admin/api/settings", {"deployment_required": False, "disable_new_device": True}, token=TOKEN)
    _, r = req("POST", "/api/internal/hbbs/check", {"op": "register_pk", "id": "555555555", "uuid": "eA", "old_id": ""})
    check("disable_new_device blocks unknown", r.get("result") == "not_deployed", r)
    _, r = req("POST", "/api/internal/hbbs/check", {"op": "register_pk", "id": "987654321", "uuid": "bmV3", "old_id": ""})
    check("known device unaffected by disable_new_device", r.get("result") == "ok", r)
    _, _ = req("PUT", "/admin/api/settings", {"disable_new_device": False}, token=TOKEN)

    print("== punch access control")
    # requester device with no owner
    _, _ = req("POST", "/api/internal/hbbs/check", {"op": "register_pk", "id": "444444444", "uuid": "dW5vd25lZA==", "old_id": ""})
    _, _ = req("PUT", "/admin/api/settings", {"access_require_login": True}, token=TOKEN)
    _, r = req("POST", "/api/internal/hbbs/check", {"op": "punch", "from_id": "444444444", "to_id": ID})
    check("access_require_login denies unbound controller", r.get("result") == "deny", r)
    _, r = req("POST", "/api/internal/hbbs/check", {"op": "punch", "from_id": "999999999", "to_id": ID})
    check("access_require_login allows bound controller (bob)", r.get("result") == "ok", r)
    _, _ = req("PUT", "/admin/api/settings", {"access_require_login": False, "only_admin_access_unassigned": True}, token=TOKEN)
    # target 888888888 is unassigned; bob's device 999999999 is not admin -> deny; admin-owned device -> allow
    _, _ = req("POST", "/api/internal/hbbs/check", {"op": "register_pk", "id": "admin001", "uuid": "YWRtaW4=", "old_id": ""})
    _, _ = req("PUT", "/admin/api/devices/admin001", {"user_id": 1}, token=TOKEN)
    _, r = req("POST", "/api/internal/hbbs/check", {"op": "punch", "from_id": "999999999", "to_id": "888888888"})
    check("only_admin_access_unassigned denies non-admin", r.get("result") == "deny", r)
    _, r = req("POST", "/api/internal/hbbs/check", {"op": "punch", "from_id": "admin001", "to_id": "888888888"})
    check("only_admin_access_unassigned allows admin", r.get("result") == "ok", r)
    _, r = req("POST", "/api/internal/hbbs/check", {"op": "punch", "from_id": "999999999", "to_id": ID})
    check("assigned target unaffected", r.get("result") == "ok", r)
    _, _ = req("PUT", "/admin/api/settings", {"only_admin_access_unassigned": False}, token=TOKEN)

    print("== control role group scoping")
    _, cr = req("POST", "/admin/api/roles", {"name": "grp-a-only", "kind": "control", "permissions": {"all_groups": False, "groups": [g.get("id")]}}, token=TOKEN)
    check("create control role", cr.get("ok") is True, cr)
    _, _ = req("PUT", f"/admin/api/users/{bob_id}", {"control_role_id": cr.get("id")}, token=TOKEN)
    # target 888888888: unassigned, in no group -> bob denied
    _, r = req("POST", "/api/internal/hbbs/check", {"op": "punch", "from_id": "999999999", "to_id": "888888888"})
    check("control role denies target outside groups", r.get("result") == "deny", r)
    # put target into allowed group 'office' (g) -> allowed
    _, _ = req("PUT", "/admin/api/devices/888888888", {"device_group_id": g.get("id")}, token=TOKEN)
    _, r = req("POST", "/api/internal/hbbs/check", {"op": "punch", "from_id": "999999999", "to_id": "888888888"})
    check("control role allows target in allowed group", r.get("result") == "ok", r)
    # own device always allowed (ID is bob's own; clear group assignment check separately)
    _, r = req("POST", "/api/internal/hbbs/check", {"op": "punch", "from_id": "999999999", "to_id": ID})
    check("control role allows own device", r.get("result") == "ok", r)
    _, _ = req("PUT", f"/admin/api/users/{bob_id}", {"control_role_id": 0}, token=TOKEN)

    print("== internal secret")
    _, _ = req("PUT", "/admin/api/settings", {"internal_secret": "s3cret-key"}, token=TOKEN)
    code, _ = req("POST", "/api/internal/hbbs/check", {"op": "register_pk", "id": "x", "uuid": "", "old_id": ""}, expect=401)
    check("internal secret enforced", code == 401)
    import urllib.request as _u
    rq = _u.Request(BASE + "/api/internal/hbbs/check", data=json.dumps({"op": "register_pk", "id": "987654321", "uuid": "", "old_id": ""}).encode(),
                    headers={"Content-Type": "application/json", "X-Pro-Secret": "s3cret-key"}, method="POST")
    with _u.urlopen(rq, timeout=10) as resp:
        body = json.loads(resp.read())
    check("internal secret accepted", body.get("result") == "ok", body)
    _, _ = req("PUT", "/admin/api/settings", {"internal_secret": ""}, token=TOKEN)

    print("== invite + backup codes + session expiry + smtp")
    _, inv = req("POST", "/admin/api/invites", {"user_id": bob_id, "send_email": False}, token=TOKEN)
    check("invite created with url", "/invite?token=" in inv.get("url", ""), inv)
    tokq = inv["url"].split("token=")[1]
    _, ic = req("GET", f"/api/invite/check?token={tokq}")
    check("invite check returns name", ic.get("name") == "bob", ic)
    code, _ = req("POST", "/api/invite/accept", {"token": tokq, "password": "newpass-bob"})
    check("invite accept", code == 200)
    code, _ = req("POST", "/api/invite/accept", {"token": tokq, "password": "againpass"}, expect=404)  # reuse -> 404
    check("invite single use", code == 404)
    _, bl = req("POST", "/api/login", {"username": "bob", "password": "newpass-bob", "id": "999999999", "uuid": "Ym9i", "type": "account"})
    # bob has TFA enabled from earlier -> expect tfa_check step
    check("invite password works (tfa step)", bl.get("type") == "email_check" and bl.get("tfa_type") == "tfa_check", bl)
    _, bkc = req("POST", f"/admin/api/users/{bob_id}/tfa", {"action": "backup_codes"}, token=TOKEN)
    check("backup codes generated", len(bkc.get("codes", [])) == 8, bkc)
    bcode = bkc["codes"][0]
    _, l4 = req("POST", "/api/login", {"username": "bob", "type": "email_code", "tfaCode": bcode, "secret": bl.get("secret"), "id": "999999999", "uuid": "Ym9i"})
    check("login with backup code", l4.get("type") == "access_token" and l4.get("access_token"), l4)
    _, l5 = req("POST", "/api/login", {"username": "bob", "type": "email_code", "tfaCode": bcode, "secret": bl.get("secret"), "id": "999999999", "uuid": "Ym9i"}, expect=400)
    check("backup code single use", True)
    # new_user_enforce_tfa: new user gets a TOTP secret
    _, _ = req("PUT", "/admin/api/settings", {"new_user_enforce_tfa": True}, token=TOKEN)
    _, nu = req("POST", "/admin/api/users", {"name": "forced", "password": "forced123"}, token=TOKEN)
    check("enforce tfa auto secret", bool(nu.get("tfa_secret")) and "otpauth://" in nu.get("tfa_otpauth", ""), nu)
    _, _ = req("PUT", "/admin/api/settings", {"new_user_enforce_tfa": False}, token=TOKEN)
    _, _ = req("PUT", "/admin/api/settings", {"session_expire_hours": 1}, token=TOKEN)
    _, se = req("POST", "/api/login", {"username": "bob", "password": "newpass-bob", "id": "999999999", "uuid": "Ym9i", "type": "account"})
    check("login still works under fixed session expiry (tfa step)", se.get("type") == "email_check", se)
    _, _ = req("PUT", "/admin/api/settings", {"session_expire_hours": 0}, token=TOKEN)
    _, st_res = req("POST", "/admin/api/smtp/test", {"to": "x@example.com"}, token=TOKEN)
    check("smtp unconfigured -> ok:false", st_res.get("ok") is False and "not configured" in st_res.get("error", ""), st_res)

    print("== console audit + settings roundtrip")
    _, al = req("GET", "/admin/api/audits?kind=console&current=1&pageSize=10", token=TOKEN)
    check("console audit recorded", al.get("total", 0) >= 1 and al.get("data", [{}])[0].get("kind") == "console", al)
    _, sg = req("GET", "/admin/api/settings", token=TOKEN)
    check("access-control settings exposed", "deployment_required" in sg and "new_user_enforce_tfa" in sg and "smtp" in sg and "session_expire_hours" in sg, sg)

    print("== user groups -> device group grants")
    _, cr2 = req("POST", "/admin/api/roles", {"name": "deny-all-groups", "kind": "control", "permissions": {"all_groups": False, "groups": []}}, token=TOKEN)
    check("create deny-all control role", cr2.get("ok") is True, cr2)
    _, _ = req("PUT", f"/admin/api/users/{bob_id}", {"control_role_id": cr2.get("id")}, token=TOKEN)
    _, _ = req("PUT", "/admin/api/devices/888888888", {"device_group_id": 0}, token=TOKEN)
    _, r = req("POST", "/api/internal/hbbs/check", {"op": "punch", "from_id": "999999999", "to_id": "888888888"})
    check("control role denies (baseline)", r.get("result") == "deny", r)
    _, sg = req("POST", "/admin/api/device-groups", {"name": "secgrp"}, token=TOKEN)
    secg = sg.get("id")
    _, _ = req("PUT", "/admin/api/devices/888888888", {"device_group_id": secg}, token=TOKEN)
    _, r = req("POST", "/api/internal/hbbs/check", {"op": "punch", "from_id": "999999999", "to_id": "888888888"})
    check("still denied before user-group link", r.get("result") == "deny", r)
    _, ug = req("POST", "/admin/api/user-groups", {"name": "teamA", "note": "n"}, token=TOKEN)
    check("create user group", ug.get("ok") is True, ug)
    ugid = ug.get("id")
    _, _ = req("POST", f"/admin/api/user-groups/{ugid}/members", {"user_id": bob_id}, token=TOKEN)
    _, _ = req("POST", f"/admin/api/user-groups/{ugid}/device-groups", {"device_group_id": secg}, token=TOKEN)
    _, r = req("POST", "/api/internal/hbbs/check", {"op": "punch", "from_id": "999999999", "to_id": "888888888"})
    check("user-group grant allows punch through control role", r.get("result") == "ok", r)
    _, ugl = req("GET", "/admin/api/user-groups", token=TOKEN)
    ug0 = (ugl if isinstance(ugl, list) else [{}])[0]
    check("user group list shape", ug0.get("name") == "teamA" and any(m.get("user_id") == bob_id for m in ug0.get("members", []))
          and any(d.get("device_group_id") == secg for d in ug0.get("device_groups", [])), ug0)
    _, _ = req("DELETE", f"/admin/api/user-groups/{ugid}/device-groups/{secg}", token=TOKEN)
    _, r = req("POST", "/api/internal/hbbs/check", {"op": "punch", "from_id": "999999999", "to_id": "888888888"})
    check("unlink revokes grant", r.get("result") == "deny", r)
    _, _ = req("PUT", f"/admin/api/users/{bob_id}", {"control_role_id": 0}, token=TOKEN)

    print("== sessions")
    _, su = req("POST", "/admin/api/users", {"name": "sessuser", "password": "sesspass1"}, token=TOKEN)
    suid = su.get("id")
    _, sl = req("POST", "/api/login", {"username": "sessuser", "password": "sesspass1", "id": "121212121", "uuid": "c2Vzcw==", "type": "account"})
    stok = sl.get("access_token")
    _, sessl = req("GET", f"/admin/api/users/{suid}/sessions", token=TOKEN)
    check("sessions listed", isinstance(sessl, list) and len(sessl) >= 1 and len(sessl[0].get("key", "")) >= 8, sessl)
    key = sessl[0]["key"]
    _, sd = req("POST", f"/admin/api/users/{suid}/sessions/delete", {"key": key}, token=TOKEN)
    check("session delete removes one", sd.get("removed", 0) >= 1, sd)
    code, _ = req("POST", "/api/currentUser", {}, token=stok, expect=401)
    check("deleted session token rejected", code == 401)
    _, sl2 = req("POST", "/api/login", {"username": "sessuser", "password": "sesspass1", "id": "121212121", "uuid": "c2Vzcw==", "type": "account"})
    _, lo = req("POST", f"/admin/api/users/{suid}/logout-all", token=TOKEN)
    check("logout-all removes sessions", lo.get("removed", 0) >= 1, lo)
    code, _ = req("POST", "/api/currentUser", {}, token=sl2.get("access_token"), expect=401)
    check("logout-all invalidates token", code == 401)

    print("== smtp sink: email tfa + password reset")
    import socket, threading
    class SmtpSink:
        def __init__(self):
            self.msgs = []
            self.sock = socket.socket()
            self.sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            self.sock.bind(("0.0.0.0", 0))
            self.port = self.sock.getsockname()[1]
            self.sock.listen(5)
            threading.Thread(target=self._loop, daemon=True).start()
        def _loop(self):
            while True:
                try:
                    c, _ = self.sock.accept()
                except Exception:
                    break
                threading.Thread(target=self._handle, args=(c,), daemon=True).start()
        def _handle(self, c):
            try:
                f = c.makefile("rwb")
                c.sendall(b"220 sink ESMTP\r\n")
                data_mode = False
                buf = []
                while True:
                    line = f.readline()
                    if not line:
                        break
                    if data_mode:
                        if line.strip() == b".":
                            data_mode = False
                            raw = b"".join(buf).decode("utf-8", "replace")
                            self.msgs.append(raw)
                            buf = []
                            c.sendall(b"250 OK\r\n")
                        else:
                            buf.append(line)
                        continue
                    cmd = line.strip().upper()
                    if cmd.startswith(b"EHLO") or cmd.startswith(b"HELO"):
                        c.sendall(b"250-sink\r\n250 OK\r\n")
                    elif cmd.startswith(b"MAIL") or cmd.startswith(b"RCPT"):
                        c.sendall(b"250 OK\r\n")
                    elif cmd.startswith(b"DATA"):
                        data_mode = True
                        c.sendall(b"354 go\r\n")
                    elif cmd.startswith(b"QUIT"):
                        c.sendall(b"221 bye\r\n")
                        break
                    else:
                        c.sendall(b"250 OK\r\n")
            except Exception:
                pass
            finally:
                try:
                    c.close()
                except Exception:
                    pass
        def wait_msg(self, n, timeout=8):
            import time as _t
            end = _t.time() + timeout
            while _t.time() < end:
                if len(self.msgs) > n:
                    return self.msgs[n]
                _t.sleep(0.05)
            return ""
    def mail_text(raw):
        import base64 as _b64, re as _re
        # decode any base64 payload after the header separator
        parts = raw.split("\r\n\r\n", 1) if "\r\n\r\n" in raw else raw.split("\n\n", 1)
        body = parts[1] if len(parts) > 1 else raw
        txt = body
        try:
            joined = "".join(body.split())
            txt = _b64.b64decode(joined).decode("utf-8", "replace")
        except Exception:
            pass
        return txt
    sink = SmtpSink()
    import os as _os
    smtp_host = _os.environ.get("SMOKE_SMTP_HOST", "127.0.0.1")
    _, _ = req("PUT", "/admin/api/settings", {"smtp": {"host": smtp_host, "port": sink.port, "username": "", "password": "", "from": "noreply@test.local", "encryption": "none"}, "api_base_url": "http://example:21114"}, token=TOKEN)
    _, stt = req("POST", "/admin/api/smtp/test", {"to": "x@test.local"}, token=TOKEN)
    check("smtp sink receives test mail", stt.get("ok") is True and sink.wait_msg(0) != "", stt)
    _, mu = req("POST", "/admin/api/users", {"name": "mailuser", "password": "mailpass1", "email": "mailuser@test.local"}, token=TOKEN)
    muid = mu.get("id")
    _, _ = req("PUT", "/admin/api/settings", {"email_tfa_enabled": True}, token=TOKEN)
    n_before = len(sink.msgs)
    _, ml = req("POST", "/api/login", {"username": "mailuser", "password": "mailpass1", "id": "343434343", "uuid": "bWFpbA==", "type": "account"})
    check("email tfa returns email_check", ml.get("type") == "email_check" and ml.get("tfa_type") in ("", None) and ml.get("secret"), ml)
    raw = sink.wait_msg(n_before)
    import re as _re
    mcode = _re.search(r"\b(\d{6})\b", mail_text(raw))
    check("verification mail contains 6-digit code", bool(mcode), raw[:120])
    if mcode:
        _, ml2 = req("POST", "/api/login", {"username": "mailuser", "type": "email_code", "verificationCode": mcode.group(1), "secret": ml.get("secret"), "id": "343434343", "uuid": "bWFpbA=="})
        check("email code step 2 -> access_token", ml2.get("type") == "access_token" and ml2.get("access_token"), ml2)
    _, _ = req("PUT", "/admin/api/settings", {"email_tfa_enabled": False}, token=TOKEN)
    n_before = len(sink.msgs)
    _, rr = req("POST", "/api/password/reset-request", {"email": "mailuser@test.local"})
    check("reset request accepted", rr.get("ok") is True, rr)
    raw = sink.wait_msg(n_before)
    mtok = _re.search(r"token=([0-9a-f]{16,})", mail_text(raw))
    check("reset mail contains invite token", bool(mtok), raw[:160])
    if mtok:
        tokr = mtok.group(1)
        _, ic2 = req("GET", f"/api/invite/check?token={tokr}")
        check("reset token valid", ic2.get("name") == "mailuser", ic2)
        code, _ = req("POST", "/api/invite/accept", {"token": tokr, "password": "mailpass2"})
        check("reset password accepted", code == 200)
        _, ml3 = req("POST", "/api/login", {"username": "mailuser", "password": "mailpass2", "id": "343434343", "uuid": "bWFpbA==", "type": "account"})
        check("login with reset password", ml3.get("type") == "access_token", ml3)

    print("== address-book recycle bin")
    _, _ = req("POST", f"/api/ab/peer/add/{pg}", {"id": "444555666", "alias": "binme"}, token=TOKEN)
    code, _ = req("DELETE", f"/api/ab/peer/{pg}", ["444555666"], token=TOKEN)
    check("peer delete ok", code == 200)
    _, bins = req("GET", f"/admin/api/ab-bin?ab={pg}", token=TOKEN)
    bin_entry = next((b for b in (bins if isinstance(bins, list) else []) if b.get("peer_id") == "444555666"), None)
    check("deleted peer in bin", bin_entry is not None and bin_entry.get("peer", {}).get("alias") == "binme", bins)
    _, rr2 = req("POST", "/admin/api/ab-bin/restore", {"id": bin_entry.get("id")}, token=TOKEN)
    check("bin restore ok", rr2.get("ok") is True, rr2)
    _, peers = req("POST", f"/api/ab/peers?ab={pg}&pageSize=100", "", token=TOKEN)
    check("restored peer visible again", any(x["id"] == "444555666" for x in peers.get("data", [])), peers)
    _, _ = req("DELETE", f"/api/ab/peer/{pg}", ["444555666"], token=TOKEN)
    code, _ = req("DELETE", f"/admin/api/ab-bin?ab={pg}", token=TOKEN)
    _, bins = req("GET", f"/admin/api/ab-bin?ab={pg}", token=TOKEN)
    check("bin cleared", bins == [], bins)

    print("== only_admin_access_logs / geo relay / pubkey default")
    _, _ = req("PUT", "/admin/api/settings", {"only_admin_access_logs": True}, token=TOKEN)
    code, _ = req("GET", "/api/audit/conn?current=1&pageSize=10", token=bob_tok, expect=403)
    check("only_admin_access_logs denies non-admin audit list", code == 403)
    code, _ = req("GET", "/api/audit/conn?current=1&pageSize=10", token=TOKEN, expect=200)
    check("admin can still read audit list", code == 200)
    _, _ = req("PUT", "/admin/api/settings", {"only_admin_access_logs": False}, token=TOKEN)
    _, _ = req("PUT", "/admin/api/settings", {"relay_rules": [{"cidr": "10.0.0.0/8", "relay": "relay-a.example:21117"}]}, token=TOKEN)
    _, rl = req("POST", "/api/internal/hbbs/check", {"op": "relay", "ip": "10.1.2.3"})
    check("geo relay rule matches cidr", rl.get("relay") == "relay-a.example:21117", rl)
    _, rl2 = req("POST", "/api/internal/hbbs/check", {"op": "relay", "ip": "8.8.8.8"})
    check("geo relay no match -> empty", rl2.get("relay") == "", rl2)
    _, _ = req("PUT", "/admin/api/settings", {"relay_rules": []}, token=TOKEN)
    _, _ = req("PUT", "/admin/api/settings", {"hbbs_public_key": "PUBKEY-FROM-HBBS"}, token=TOKEN)
    _, cg2 = req("POST", "/admin/api/client-gen", {"server": "rd2.example.com"}, token=TOKEN)
    check("client-gen uses hbbs_public_key default", "key = 'PUBKEY-FROM-HBBS'" in cg2.get("config_toml", ""), cg2)
    _, sg2 = req("GET", "/admin/api/settings", token=TOKEN)
    check("v0.3 settings exposed", "email_tfa_enabled" in sg2 and "only_admin_access_logs" in sg2 and "relay_rules" in sg2 and "notice" in sg2 and "hbbs_public_key" in sg2, sg2)

    print("== disable_read_accessible / custom clients / presets / backup")
    _, _ = req("PUT", "/admin/api/settings", {"disable_read_accessible": True}, token=TOKEN)
    code, body = req("GET", "/api/users?current=1&pageSize=100&accessible=&status=1", token=bob_tok, expect=400)
    check("disable_read_accessible blocks /api/users", code == 400 and isinstance(body, dict) and "disabled" in body.get("error", ""), body)
    code, body = req("GET", "/api/peers?current=1&pageSize=100&accessible=&status=1", token=bob_tok, expect=400)
    check("disable_read_accessible blocks /api/peers", code == 400 and "disabled" in body.get("error", ""), body)
    code, body = req("GET", "/api/device-group/accessible?current=1&pageSize=100", token=bob_tok, expect=400)
    check("disable_read_accessible blocks device-group accessible", code == 400, body)
    _, _ = req("PUT", "/admin/api/settings", {"disable_read_accessible": False}, token=TOKEN)

    _, cc = req("POST", "/admin/api/custom-clients", {"name": "cc1", "server": "rd.example.com", "presets": {"user_name": "bob", "device_group_name": "office", "address_book_name": "Team AB", "address_book_alias": "srv-auto", "note": "n"}}, token=TOKEN)
    check("custom client create", cc.get("ok") is True, cc)
    ccid = cc.get("id")
    _, ccl = req("GET", "/admin/api/custom-clients", token=TOKEN)
    check("custom client listed", isinstance(ccl, list) and any(x["id"] == ccid and x["version"] == 1 for x in ccl), ccl)
    _, ccg = req("POST", f"/admin/api/custom-clients/{ccid}/render", {}, token=TOKEN)
    toml = ccg.get("config_toml", "")
    check("render toml has server+presets", "custom-rendezvous-server = 'rd.example.com'" in toml and "preset-user-name = 'bob'" in toml
          and "preset-device-group-name = 'office'" in toml and "preset-address-book-name = 'Team AB'" in toml
          and "preset-address-book-alias = 'srv-auto'" in toml and ccg.get("version") == 1, ccg)
    _, ccu = req("PUT", f"/admin/api/custom-clients/{ccid}", {"key": "KKK", "presets": {"user_name": "bob", "note": "n2"}}, token=TOKEN)
    check("custom client update", ccu.get("ok") is True, ccu)
    _, ccg2 = req("POST", f"/admin/api/custom-clients/{ccid}/render", {}, token=TOKEN)
    toml2 = ccg2.get("config_toml", "")
    check("render after update: v2 + new key/note", ccg2.get("version") == 2 and "key = 'KKK'" in toml2 and "preset-note = 'n2'" in toml2 and "preset-user-name = 'bob'" in toml2, ccg2)
    check("presets replaced on update", "preset-address-book-alias" not in toml2, toml2)
    code, _ = req("DELETE", f"/admin/api/custom-clients/{ccid}", token=TOKEN)
    check("custom client delete", code == 200)

    _, si2 = req("POST", "/api/sysinfo", {"id": "666777888", "uuid": "cHJlc2V0", "username": "u", "hostname": "H", "os": "Linux", "version": "1.5.5",
                                            "preset-user-name": "bob", "preset-device-group-name": "preset-grp", "preset-note": "pn1"})
    check("preset sysinfo returns UPDATED", si2 == "SYSINFO_UPDATED", si2)
    _, dv2 = req("GET", "/admin/api/devices/666777888", token=TOKEN)
    check("preset sysinfo assigned user/group/note", dv2.get("user_name") == "bob" and dv2.get("device_group_name") == "preset-grp" and dv2.get("note") == "pn1", dv2)

    import urllib.request as _u2
    rqb = _u2.Request(BASE + "/admin/api/backup", headers={"Authorization": "Bearer " + TOKEN})
    with _u2.urlopen(rqb, timeout=20) as respb:
        bdata = respb.read()
    check("backup returns sqlite snapshot", bdata[:15] == b"SQLite format 3" and len(bdata) > 10000, len(bdata))
    code, _ = req("GET", "/admin/api/backup", expect=401)
    check("backup requires auth", code == 401)
    _, sg3 = req("GET", "/admin/api/settings", token=TOKEN)
    check("v0.4 settings exposed", "disable_read_accessible" in sg3, sg3)

    print("== team info")
    _, _ = req("PUT", "/admin/api/settings", {"team_name": "Acme Ops", "team_contact": "ops@acme.test", "team_note": "n"}, token=TOKEN)
    _, ti = req("GET", "/admin/api/team-info", token=TOKEN)
    check("team-info returns profile", ti.get("name") == "Acme Ops" and ti.get("contact") == "ops@acme.test" and ti.get("devices_total", 0) >= 1, ti)
    _, ov2 = req("GET", "/admin/api/overview", token=TOKEN)
    check("overview includes team_name", ov2.get("team_name") == "Acme Ops", ov2)

    print("== geo rules (no db) / cidr precedence / geoip status")
    _, _ = req("PUT", "/admin/api/settings", {"geo_rules": {"CN": "relay-cn.example:21117", "default": "relay-def.example:21117"}}, token=TOKEN)
    _, rl = req("POST", "/api/internal/hbbs/check", {"op": "relay", "ip": "8.8.8.8"})
    check("geo rules default fallback without db", rl.get("relay") == "relay-def.example:21117" and rl.get("source") == "geo-default", rl)
    _, _ = req("PUT", "/admin/api/settings", {"relay_rules": [{"cidr": "8.8.8.0/24", "relay": "cidr-wins:21117"}]}, token=TOKEN)
    _, rl = req("POST", "/api/internal/hbbs/check", {"op": "relay", "ip": "8.8.8.8"})
    check("cidr rules take precedence over geo rules", rl.get("relay") == "cidr-wins:21117" and rl.get("source") == "cidr", rl)
    _, _ = req("PUT", "/admin/api/settings", {"relay_rules": [], "geo_rules": {}}, token=TOKEN)
    _, rl = req("POST", "/api/internal/hbbs/check", {"op": "relay", "ip": "8.8.8.8"})
    check("no rules -> empty", rl.get("relay") == "", rl)
    _, gs = req("GET", "/admin/api/geoip/status", token=TOKEN)
    check("geoip status shape", "present" in gs and "url" in gs and "proxy" in gs and "default_url" in gs, gs)
    _, sg4 = req("GET", "/admin/api/settings", token=TOKEN)
    check("v0.6 settings exposed", "geoip_proxy" in sg4 and "geo_rules" in sg4 and "geoip_url" in sg4, sg4)
    code, _ = req("POST", "/admin/api/geoip/update", {}, token=bob_tok, expect=403)
    check("geoip update requires settings scope", code == 403)

    if _os.environ.get("SMOKE_TEST_GEOIP") == "1":
        print("== geoip live update (env-gated, proxy from SMOKE_GEOIP_PROXY)")
        proxy = _os.environ.get("SMOKE_GEOIP_PROXY", "")
        if proxy:
            _, _ = req("PUT", "/admin/api/settings", {"geoip_proxy": proxy}, token=TOKEN)
        _, gu = req("POST", "/admin/api/geoip/update", {}, token=TOKEN)
        check("geoip update ok", gu.get("ok") is True and gu.get("size", 0) > 100000, gu)
        check("geoip update does not echo proxy", "proxy" not in gu, gu)
        _, gs = req("GET", "/admin/api/geoip/status", token=TOKEN)
        check("geoip present after update", gs.get("present") is True and gs.get("size", 0) > 100000, gs)
        _, _ = req("PUT", "/admin/api/settings", {"geo_rules": {"CN": "relay-cn.example:21117", "US": "relay-us.example:21117", "default": "relay-def.example:21117"}}, token=TOKEN)
        _, rl = req("POST", "/api/internal/hbbs/check", {"op": "relay", "ip": "223.5.5.5"})
        check("geo lookup CN -> relay-cn", rl.get("relay") == "relay-cn.example:21117" and rl.get("source") == "geo" and rl.get("country") == "CN", rl)
        _, rl = req("POST", "/api/internal/hbbs/check", {"op": "relay", "ip": "8.8.8.8"})
        check("geo lookup US -> relay-us", rl.get("relay") == "relay-us.example:21117" and rl.get("source") == "geo", rl)
        _, _ = req("PUT", "/admin/api/settings", {"geo_rules": {}}, token=TOKEN)
        if proxy:
            _, _ = req("PUT", "/admin/api/settings", {"geoip_proxy": ""}, token=TOKEN)

    print("== v0.7: login/2FA rate limits, record quota, see-other-group, cli ID_TAKEN, audit coverage")
    _, _ = req("POST", "/admin/api/users", {"name": "rluser", "password": "rlpass1"}, token=TOKEN)
    for i in range(10):
        code, _ = req("POST", "/api/login", {"username": "rluser", "password": "wrong", "id": "", "uuid": "", "type": "account"}, expect=400)
    code, body = req("POST", "/api/login", {"username": "rluser", "password": "rlpass1", "id": "", "uuid": "", "type": "account"}, expect=429)
    check("login locked after 10 failures (429)", code == 429 and isinstance(body, dict), body)
    _, okuser = req("POST", "/api/login", {"username": "sessuser", "password": "sesspass1", "id": "121212121", "uuid": "c2Vzcw==", "type": "account"})
    check("other users unaffected by lockout", okuser.get("type") == "access_token", okuser)

    _, tfa_user = req("POST", "/admin/api/users", {"name": "tfa2", "password": "tfa2pass"}, token=TOKEN)
    _, tfa_en = req("POST", f"/admin/api/users/{tfa_user['id']}/tfa", {"enable": True}, token=TOKEN)
    _, st1 = req("POST", "/api/login", {"username": "tfa2", "password": "tfa2pass", "id": "", "uuid": "", "type": "account"})
    check("tfa2 step1 asks tfa", st1.get("tfa_type") == "tfa_check", st1)
    for i in range(10):
        code, _ = req("POST", "/api/login", {"username": "tfa2", "type": "email_code", "tfaCode": "000000", "secret": st1["secret"], "id": "", "uuid": ""}, expect=400)
    code, body = req("POST", "/api/login", {"username": "tfa2", "type": "email_code", "tfaCode": "000000", "secret": st1["secret"], "id": "", "uuid": ""}, expect=429)
    check("tfa step2 locked after 10 wrong codes (per user)", code == 429, body)
    _, st2 = req("POST", "/api/login", {"username": "tfa2", "password": "tfa2pass", "id": "", "uuid": "", "type": "account"})
    check("tfa2 re-login issues a new secret", st2.get("tfa_type") == "tfa_check" and st2.get("secret") != st1.get("secret"), st2)
    code, body = req("POST", "/api/login", {"username": "tfa2", "type": "email_code", "tfaCode": "000000", "secret": st2["secret"], "id": "", "uuid": ""}, expect=429)
    check("R1: fresh secret does not reset the code limit (per-user)", code == 429, body)

    _, _ = req("PUT", "/admin/api/settings", {"record_quota_mb": 1}, token=TOKEN)
    code, _ = req("POST", "/api/record?type=new&file=quota_test.dat", b"")
    code, body = req("POST", "/api/record?type=part&file=quota_test.dat&offset=0&length=2097152", b"x" * 2097152, expect=400)
    check("record quota blocks oversize upload", code == 400 and "quota" in body.get("error", ""), body)
    req("POST", "/api/record?type=remove&file=quota_test.dat", b"")
    _, _ = req("PUT", "/admin/api/settings", {"record_quota_mb": 0}, token=TOKEN)

    _, before = req("GET", "/api/peers?current=1&pageSize=100&accessible=&status=1", token=bob_tok)
    n_before = before.get("total", 0)
    _, _ = req("PUT", "/admin/api/settings", {"allow_non_admin_see_other_group": True}, token=TOKEN)
    _, after_ = req("GET", "/api/peers?current=1&pageSize=100&accessible=&status=1", token=bob_tok)
    check("allow_non_admin_see_other_group exposes all devices", after_.get("total", 0) > n_before, (n_before, after_.get("total")))
    _, _ = req("PUT", "/admin/api/settings", {"allow_non_admin_see_other_group": False}, token=TOKEN)

    _, tok3 = req("POST", "/admin/api/api-tokens", {"name": "cli-taken"}, token=TOKEN)
    _, dep = req("POST", "/api/devices/deploy", {"id": "224466880", "uuid": "dTE=", "pk": "cGs="}, token=tok3["token"])
    code, body = req("POST", "/api/devices/cli", {"id": "224466880", "uuid": "b3RoZXI="}, token=tok3["token"], expect=400)
    check("cli rejects different uuid for deployed id (ID_TAKEN)", code == 400 and "ID_TAKEN" in body.get("error", ""), body)
    code, _ = req("POST", "/api/devices/cli", {"id": "224466880", "uuid": "dTE=", "note": "ok-cli"}, token=tok3["token"])
    check("cli still works with matching uuid", code == 200)

    _, _ = req("PUT", "/admin/api/devices/224466880", {"note": "audited"}, token=TOKEN)
    _, al2 = req("GET", "/admin/api/audits?kind=console&current=1&pageSize=20", token=TOKEN)
    check("device.update audited", any(x.get("action") == "device.update" for x in al2.get("data", [])), al2)
    _, sg5 = req("GET", "/admin/api/settings", token=TOKEN)
    check("v0.7 settings exposed", "record_quota_mb" in sg5 and "allow_non_admin_see_other_group" in sg5, sg5)

    print("== v0.8: trusted proxy client IP for login rate limiting")
    _, _ = req("POST", "/admin/api/users", {"name": "hdrtest", "password": "hdrpass1"}, token=TOKEN)
    _, _ = req("PUT", "/admin/api/settings", {"trusted_proxies": "10.0.0.0/8"}, token=TOKEN)
    for i in range(10):
        code, _ = req("POST", "/api/login", {"username": "hdrtest", "password": "wrong", "id": "", "uuid": "", "type": "account"}, headers={"X-Real-IP": "203.0.113.5"}, expect=400)
    code, body = req("POST", "/api/login", {"username": "hdrtest", "password": "hdrpass1", "id": "", "uuid": "", "type": "account"}, headers={"X-Real-IP": "203.0.113.6"}, expect=429)
    check("untrusted X-Real-IP is ignored (peer IP used)", code == 429, body)

    _, _ = req("PUT", "/admin/api/settings", {"trusted_proxies": ""}, token=TOKEN)  # default: local
    _, _ = req("POST", "/admin/api/users", {"name": "hdrtest2", "password": "hdrpass2"}, token=TOKEN)
    for i in range(10):
        code, _ = req("POST", "/api/login", {"username": "hdrtest2", "password": "wrong", "id": "", "uuid": "", "type": "account"}, headers={"X-Real-IP": "203.0.113.5"}, expect=400)
    _, hok = req("POST", "/api/login", {"username": "hdrtest2", "password": "hdrpass2", "id": "", "uuid": "", "type": "account"}, headers={"X-Real-IP": "203.0.113.6"})
    check("trusted X-Real-IP is honoured (per real client IP)", hok.get("type") == "access_token", hok)
    code, body = req("POST", "/api/login", {"username": "hdrtest2", "password": "hdrpass2", "id": "", "uuid": "", "type": "account"}, headers={"X-Real-IP": "203.0.113.5"}, expect=429)
    check("forwarded IP keeps its own lockout", code == 429, body)

    _, _ = req("POST", "/admin/api/users", {"name": "hdrtest3", "password": "hdrpass3"}, token=TOKEN)
    for i in range(10):
        code, _ = req("POST", "/api/login", {"username": "hdrtest3", "password": "wrong", "id": "", "uuid": "", "type": "account"}, headers={"X-Forwarded-For": "198.51.100.1, 203.0.113.7"}, expect=400)
    _, hok3 = req("POST", "/api/login", {"username": "hdrtest3", "password": "hdrpass3", "id": "", "uuid": "", "type": "account"}, headers={"X-Forwarded-For": "198.51.100.1, 203.0.113.8"})
    check("X-Forwarded-For right-most IP drives the lockout", hok3.get("type") == "access_token", hok3)
    code, _ = req("POST", "/api/login", {"username": "hdrtest3", "password": "hdrpass3", "id": "", "uuid": "", "type": "account"}, headers={"X-Forwarded-For": "198.51.100.1, 203.0.113.7"}, expect=429)
    check("locked forwarded IP rejected", code == 429)
    _, sg6 = req("GET", "/admin/api/settings", token=TOKEN)
    check("v0.8 settings exposed", "trusted_proxies" in sg6 and "ip_header" in sg6, sg6)

    print()
    if FAILS:
        print(f"FAILED: {len(FAILS)} checks")
        for f in FAILS:
            print("  -", f)
        sys.exit(1)
    print("ALL CHECKS PASSED")


if __name__ == "__main__":
    main()
