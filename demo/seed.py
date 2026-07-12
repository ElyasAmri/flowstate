#!/usr/bin/env python3
"""Seed the demo: sign in as admin, push + publish the flows, create the
staff accounts. Idempotent — safe to re-run against a live server."""
import json
import pathlib
import sys
import urllib.error
import urllib.request

BASE = sys.argv[1] if len(sys.argv) > 1 else "http://localhost:8080"
ADMIN_PASSWORD = sys.argv[2] if len(sys.argv) > 2 else "flowstate-demo"
HERE = pathlib.Path(__file__).parent


def call(method, path, body=None, token=None, ok_statuses=(200, 204)):
    req = urllib.request.Request(f"{BASE}{path}", method=method)
    if token:
        req.add_header("Authorization", f"Bearer {token}")
    data = None
    if body is not None:
        req.add_header("Content-Type", "application/json")
        data = json.dumps(body, ensure_ascii=False).encode()
    try:
        with urllib.request.urlopen(req, data=data) as resp:
            raw = resp.read()
            return resp.status, json.loads(raw) if raw else None
    except urllib.error.HTTPError as e:
        detail = e.read().decode(errors="replace")
        if e.code in ok_statuses:
            return e.code, None
        raise SystemExit(f"seed failed: {method} {path} -> {e.code}: {detail}")


def main():
    _, login = call("POST", "/api/auth/login",
                    {"username": "admin", "password": ADMIN_PASSWORD})
    token = login["token"]

    for channel in json.loads((HERE / "channels.json").read_text()):
        call("PUT", f"/api/channels/{channel['id']}", channel, token)
        print(f"  channel {channel['id']}")

    for flow_file in sorted((HERE / "flows").glob("*.json")):
        flow = json.loads(flow_file.read_text())
        call("PUT", f"/api/flows/{flow['id']}", flow, token)
        _, published = call("POST", f"/api/flows/{flow['id']}/publish", {}, token)
        print(f"  flow {flow['id']} published v{published['version']}")

    for username, display, role, password in [
        ("rana", "رنا الكواري", "bureaucrat", "clerk-pass-1"),
        ("sami", "سامي الدوسري", "policy_maker", "policy-pass-1"),
    ]:
        status, _ = call(
            "POST", "/api/users",
            {"username": username, "displayName": display, "role": role,
             "password": password},
            token, ok_statuses=(200, 409),  # 409: already seeded
        )
        print(f"  user {username} ({role}){' — existed' if status == 409 else ''}")


if __name__ == "__main__":
    main()
