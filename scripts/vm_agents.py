#!/usr/bin/env python3
"""An agent and its person, for the VM node (`docs/mcp.md`).

The person's half goes through `vm_console`, a browser with scripting
off, so every form is the one the console drew. The agent's half is the
protocol written by hand: registration, the authorization code flow with
PKCE, and MCP calls with what revision 2026-07-28 requires of each.

    scripts/vm_agents.py open                 # sign in, turn the door on
    scripts/vm_agents.py close
    scripts/vm_agents.py ceiling <project> <nobody|queries|control>
    scripts/vm_agents.py connect              # register, authorize, agree, redeem
    scripts/vm_agents.py call <tool> '<json arguments>' [accept|decline]
    WABOT_VM_PAGES=1 scripts/vm_agents.py call request_access '<json>' [accept|decline]
    scripts/vm_agents.py approve <request-url> <level> <hours>
    scripts/vm_agents.py raw <method> [anonymous]

`call` with `accept` or `decline` answers what the tool asks its person
before it acts. With `WABOT_VM_PAGES=1` the client says it can be sent to
a page, and `accept` is then its person agreeing to open the one it was
shown — which approves nothing: `approve` is still what does, and the
call waits for it. **This is not an MCP client anybody ships**: it was
written from the same reading of the protocol as the server, so it shows
that the node does what was meant and says nothing about what Claude
Code or claude.ai send.

Signs in with the password in `~/.cache/wabot-vm-console/admin.credentials`
(`user=`, `password=`), which works within five minutes of signing in for
what asks to be proven again. Needs `pip install requests beautifulsoup4`.
"""

import base64
import hashlib
import json
import os
import secrets
import sys
import urllib.parse
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import requests  # noqa: E402
import vm_console as vc  # noqa: E402

BASE = vc.BASE
STATE = vc.JARS / "agent.json"
VERSION = "2026-07-28"


# What this client says it can do. `WABOT_VM_PAGES=1` is a client that
# can also be sent to a page, as Claude Code is on this revision: the
# node then answers `request_access` by asking it to open the approval.
CAPABILITIES = {
    "elicitation": {"form": {}, "url": {}} if os.environ.get("WABOT_VM_PAGES") else {"form": {}}
}


def state():
    return json.loads(STATE.read_text()) if STATE.exists() else {}


def keep(**more):
    now = state()
    now.update(more)
    STATE.parent.mkdir(parents=True, exist_ok=True)
    STATE.write_text(json.dumps(now, indent=1))
    STATE.chmod(0o600)


def signed_in():
    s = vc.session("admin")
    creds = dict(
        line.strip().split("=", 1)
        for line in open(Path.home() / ".cache/wabot-vm-console/admin.credentials")
        if "=" in line
    )
    r = vc.get(s, "/account", follow=False)
    if r.status_code != 200:
        r = vc.post(s, "/sign-in", {"username": creds["user"], "password": creds["password"]})
        print("signed in:", r.status_code, r.url)
    return s


def rpc(method, params, token=None, capabilities=None):
    params = dict(params)
    params["_meta"] = {
        "io.modelcontextprotocol/protocolVersion": VERSION,
        "io.modelcontextprotocol/clientCapabilities": capabilities
        if capabilities is not None
        else CAPABILITIES,
        "io.modelcontextprotocol/clientInfo": {"name": "vm-walk", "version": "1"},
    }
    headers = {
        "content-type": "application/json",
        "mcp-protocol-version": VERSION,
        "mcp-method": method,
    }
    if method == "tools/call":
        headers["mcp-name"] = params["name"]
    if token:
        headers["authorization"] = f"Bearer {token}"
    r = requests.post(
        BASE + "/mcp",
        headers=headers,
        data=json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}),
        verify=False,
    )
    return r


def main(argv):
    if not argv:
        print(__doc__)
        return
    verb, rest = argv[0], argv[1:]
    if verb == "open":
        s = signed_in()
        page = "/node/allows"
        r = vc.get(s, page)
        print("allows page:", r.status_code, "agents card:", "/node/agents" in r.text)
        r = vc.submit(s, page, r"/node/agents$", {"agents": "1"})
        print("door:", r.status_code, r.url, vc.errors(r.text))
    elif verb == "close":
        s = signed_in()
        r = vc.submit(s, "/node/allows", r"/node/agents$", {}, drop=("agents",))
        print("door:", r.status_code, r.url, vc.errors(r.text))
    elif verb == "ceiling":
        project, word = rest
        s = signed_in()
        page = f"/projects/{project}/settings/agents"
        r = vc.submit(s, page, r"/settings/agents$", {"agents": word})
        print("ceiling:", r.status_code, r.url, vc.errors(r.text))
    elif verb == "connect":
        s = signed_in()
        r = requests.post(
            BASE + "/oauth/register",
            json={"client_name": "VM walk", "redirect_uris": ["http://localhost/callback"]},
            verify=False,
        )
        print("register:", r.status_code)
        client_id = r.json()["client_id"]
        verifier = secrets.token_urlsafe(48)
        challenge = (
            base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).rstrip(b"=").decode()
        )
        query = urllib.parse.urlencode(
            {
                "client_id": client_id,
                "redirect_uri": "http://localhost:51234/callback",
                "response_type": "code",
                "code_challenge": challenge,
                "code_challenge_method": "S256",
                "resource": BASE + "/mcp",
                "state": "walk",
            }
        )
        r = vc.get(s, "/oauth/authorize?" + query, follow=False)
        consent = r.headers.get("location")
        print("authorize:", r.status_code, consent)
        page = vc.get(s, consent)
        print("consent page:", page.status_code, vc.text(page.text, ".reading")[:400])
        r = vc.submit(s, consent, r"/approve$", follow=False)
        back = r.headers.get("location", "")
        print("agreed:", r.status_code, back[:120])
        code = urllib.parse.parse_qs(urllib.parse.urlparse(back).query)["code"][0]
        r = requests.post(
            BASE + "/oauth/token",
            data={
                "grant_type": "authorization_code",
                "code": code,
                "code_verifier": verifier,
                "client_id": client_id,
            },
            verify=False,
        )
        print("token:", r.status_code, {k: (v if k in ("token_type", "expires_in", "scope") else "…") for k, v in r.json().items()})
        keep(client_id=client_id, **r.json())
    elif verb == "call":
        tool, arguments = rest[0], json.loads(rest[1]) if len(rest) > 1 else {}
        answer = rest[2] if len(rest) > 2 else None
        token = state().get("access_token")
        r = rpc("tools/call", {"name": tool, "arguments": arguments}, token)
        body = r.json() if r.headers.get("content-type", "").startswith("application/json") else r.text
        result = body.get("result", body) if isinstance(body, dict) else body
        if isinstance(result, dict) and result.get("resultType") == "input_required" and answer:
            print("asked:", json.dumps(result["inputRequests"], indent=1))
            responses = {key: {"action": answer} for key in result["inputRequests"]}
            r = rpc(
                "tools/call",
                {
                    "name": tool,
                    "arguments": arguments,
                    "requestState": result["requestState"],
                    "inputResponses": responses,
                },
                token,
            )
            result = r.json().get("result", r.json())
        print(r.status_code, r.headers.get("www-authenticate", ""))
        if isinstance(result, dict) and "content" in result:
            print("isError:", result.get("isError", False))
            for block in result["content"]:
                text = block.get("text", "")
                try:
                    print(json.dumps(json.loads(text), indent=1)[:6000])
                except Exception:
                    print(text[:6000])
        else:
            print(json.dumps(result, indent=1)[:3000] if not isinstance(result, str) else result[:3000])
    elif verb == "approve":
        url, level, hours = rest
        s = signed_in()
        page = urllib.parse.urlparse(url).path
        shown = vc.get(s, page)
        print("request page:", shown.status_code, vc.text(shown.text, ".reading")[:500])
        r = vc.submit(s, page, r"/approve$", {"level": level, "hours": hours}, follow=False)
        print("approved:", r.status_code, r.headers.get("location"))
    elif verb == "raw":
        method = rest[0]
        r = rpc(method, {}, state().get("access_token") if len(rest) < 2 else None)
        print(r.status_code, dict(r.headers).get("www-authenticate", ""), r.text[:1500])
    else:
        print(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
