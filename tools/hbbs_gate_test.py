#!/usr/bin/env python3
"""End-to-end check of the patched hbbs <-> rustdesk-pro gateway using raw protobuf over UDP.
Prereqs: rustdesk-pro running on 21114; hbbs started with PRO_API_URL=http://127.0.0.1:21114 on port 21416.
Usage: python3 hbbs_gate_test.py <pro_base> <hbbs_host> <hbbs_port>"""
import json
import socket
import sys
import urllib.request

PRO = sys.argv[1].rstrip("/") if len(sys.argv) > 1 else "http://127.0.0.1:21114"
HBBS_HOST = sys.argv[2] if len(sys.argv) > 2 else "127.0.0.1"
HBBS_PORT = int(sys.argv[3]) if len(sys.argv) > 3 else 21416


def varint(n):
    out = bytearray()
    while True:
        b = n & 0x7F
        n >>= 7
        if n:
            out.append(b | 0x80)
        else:
            out.append(b)
            return bytes(out)


def tag(field, wire):
    return varint((field << 3) | wire)


def ld(field, data):
    if isinstance(data, str):
        data = data.encode()
    return tag(field, 2) + varint(len(data)) + data


def vi(field, n):
    return tag(field, 0) + varint(n)


def parse(data):
    """Return {field: [values]} - varints as int, length-delimited as bytes."""
    out = {}
    i = 0
    while i < len(data):
        key = 0
        shift = 0
        while True:
            b = data[i]; i += 1
            key |= (b & 0x7F) << shift
            shift += 7
            if not b & 0x80:
                break
        field, wire = key >> 3, key & 7
        if wire == 0:
            v = 0; shift = 0
            while True:
                b = data[i]; i += 1
                v |= (b & 0x7F) << shift
                shift += 7
                if not b & 0x80:
                    break
            out.setdefault(field, []).append(v)
        elif wire == 2:
            ln = 0; shift = 0
            while True:
                b = data[i]; i += 1
                ln |= (b & 0x7F) << shift
                shift += 7
                if not b & 0x80:
                    break
            out.setdefault(field, []).append(data[i:i + ln]); i += ln
        elif wire == 5:
            i += 4
        elif wire == 1:
            i += 8
        else:
            raise ValueError("wire %d" % wire)
    return out


def send_register_pk(dev_id, uuid=b"0123456789abcdef", pk=b"PUBLICKEY-PLACEHOLDER-0123456789"):
    rk = ld(1, dev_id) + ld(2, uuid) + ld(3, pk)
    msg = ld(15, rk)  # RendezvousMessage.register_pk = 15
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.settimeout(4)
    s.sendto(msg, (HBBS_HOST, HBBS_PORT))
    try:
        data, _ = s.recvfrom(4096)
    except socket.timeout:
        return None
    finally:
        s.close()
    top = parse(data)
    if 16 not in top:  # register_pk_response = 16
        return "no-response"
    rsp = parse(top[16][0])
    # proto3 omits zero/default enum values: missing result field means OK (0)
    return rsp.get(1, [0])[0]  # result enum


def api(method, path, body=None, token=None):
    data = json.dumps(body).encode() if body is not None else None
    headers = {"Content-Type": "application/json"}
    if token:
        headers["Authorization"] = "Bearer " + token
    r = urllib.request.Request(PRO + path, data=data, headers=headers, method=method)
    with urllib.request.urlopen(r, timeout=10) as resp:
        t = resp.read().decode()
        return json.loads(t) if t.strip() else None


def main():
    tok = api("POST", "/api/login", {"username": "admin", "password": "test1234", "type": "account"})["access_token"]
    fails = []

    def check(name, cond, extra=""):
        print(("  ok   " if cond else "  FAIL ") + name + ("" if cond else " " + str(extra)))
        if not cond:
            fails.append(name)

    api("PUT", "/admin/api/settings", {"deployment_required": False, "disable_new_device": False, "internal_secret": ""}, token=tok)
    dev = "24681012"
    # make the run idempotent: forget previous test devices / registrations
    for d in (dev, "13579246"):
        try:
            api("DELETE", f"/admin/api/devices/{d}", token=tok)
        except Exception:
            pass
    import time as _t
    _t.sleep(1)
    r = send_register_pk(dev)
    check("register_pk allowed by default -> OK(0)", r == 0, r)
    try:
        d = api("GET", f"/admin/api/devices/{dev}", token=tok)
        check("hbbs register auto-created device in console", d.get("id") == dev, d)
    except Exception as e:
        check("hbbs register auto-created device in console", False, e)

    api("PUT", "/admin/api/settings", {"deployment_required": True}, token=tok)
    r = send_register_pk(dev)
    check("deployment_required -> undeployed device gets NOT_DEPLOYED(8)", r == 8, r)
    r = send_register_pk("13579246")
    check("deployment_required -> new device gets NOT_DEPLOYED(8)", r == 8, r)
    tok2 = api("POST", "/admin/api/api-tokens", {"name": "gate-test"}, token=tok)["token"]
    dep = api("POST", "/api/devices/deploy", {"id": dev, "uuid": "MDEyMzQ1Njc4OWFiY2RlZg==", "pk": "cGs="}, token=tok2)
    check("deploy API OK", dep.get("result") == "OK", dep)
    r = send_register_pk(dev)
    check("deployed device registers -> OK(0)", r == 0, r)
    api("PUT", "/admin/api/settings", {"deployment_required": False}, token=tok)

    if fails:
        print("FAILED:", fails)
        sys.exit(1)
    print("ALL GATE CHECKS PASSED")


if __name__ == "__main__":
    main()
