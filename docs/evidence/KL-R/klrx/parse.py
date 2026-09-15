#!/usr/bin/env python3
"""KL-R recogniser: parse a shim JSONL log, find the client->server `initialize`
request, correlate the server->client response by JSON-RPC id, print exact
JSON-pointer lookups with value types. Missing key prints <MISSING>.
Exit 0 only when exactly one initialize request and exactly one id-matched response."""
import json, sys

MISSING = object()


def ptr(doc, pointer):
    cur = doc
    for tok in pointer.lstrip("/").split("/"):
        tok = tok.replace("~1", "/").replace("~0", "~")
        if isinstance(cur, dict) and tok in cur:
            cur = cur[tok]
        else:
            return MISSING
    return cur


def show(label, doc, pointer):
    v = ptr(doc, pointer)
    if v is MISSING:
        print("%s %s = <MISSING>" % (label, pointer))
    else:
        print("%s %s = %s (type=%s)" % (label, pointer, json.dumps(v, sort_keys=True), type(v).__name__))


frames = []
for line in open(sys.argv[1], encoding="utf-8"):
    rec = json.loads(line)
    if rec["dir"] == "meta":
        print("META", rec["raw"])
        continue
    try:
        frames.append((rec["dir"], json.loads(rec["raw"])))
    except json.JSONDecodeError:
        print("NONJSON", rec["dir"], rec["raw"][:200])

reqs = [m for d, m in frames if d == "client->server" and m.get("method") == "initialize"]
print("initialize_requests=%d" % len(reqs))
if len(reqs) != 1:
    sys.exit(2)
req = reqs[0]
resps = [m for d, m in frames
         if d == "server->client" and "method" not in m and "id" in m and m["id"] == req.get("id")]
print("matching_responses_by_id=%d id=%s" % (len(resps), json.dumps(req.get("id"))))
print("REQUEST_RAW", json.dumps(req, sort_keys=True))
for p in ["/params/protocolVersion", "/params/capabilities", "/params/capabilities/experimental",
          "/params/capabilities/sampling", "/params/capabilities/elicitation",
          "/params/capabilities/roots", "/params/clientInfo"]:
    show("REQ", req, p)
if len(resps) != 1:
    sys.exit(3)
resp = resps[0]
print("RESPONSE_RAW", json.dumps(resp, sort_keys=True))
for p in ["/result/protocolVersion", "/result/capabilities", "/result/capabilities/experimental",
          "/result/capabilities/experimental/claude~1channel", "/result/capabilities/tools",
          "/result/serverInfo"]:
    show("RESP", resp, p)
print("OTHER_FRAMES", json.dumps([(d, m.get("method"), m.get("id")) for d, m in frames
                                  if m.get("method") != "initialize" and m is not resp]))
