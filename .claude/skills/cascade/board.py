"""SUPERSEDED: proto/server.py serves the board and proto/project.py projects it.

The cascade board: see the work, click a node, answer on it — and the orchestrator hears you.

WHY THIS EXISTS. Cascade state is 8,000+ JSON records. The developer cannot read them, so every
decision reaches him as prose in a chat window, where his answer arrives without the node it is about
and the orchestrator's questions scroll away. This serves the same records as a page he can open from
his phone, and turns his answer into a comment ON THE RECORD plus one line on a channel the
orchestrator watches.

IT HOLDS NO STATE AND NO POLICY. Columns are `advance.classify`'s own keys; a node is rendered from
`node.py show`'s projection; the ONLY write is a comment through `node.py`. Nothing is cached: the
whole corpus parses in well under a second, so every request re-reads the truth.

IT DIES when Hylla's own kanban reads cascade records, renders them, and takes a comment back —
all three on real data. It is scaffolding on scaffolding: when the cascade `.py` tools retire, so
does this. No second write route, ever.

    python3 -B .claude/skills/cascade/board.py                 # localhost only
    python3 -B .claude/skills/cascade/board.py --lan           # reachable from your phone
    python3 -B .claude/skills/cascade/board.py --port 8787 --lan

THE DEVELOPER STARTS IT, NEVER AN AGENT (HYLLA.md: agents bind no listening sockets).
"""

import argparse
import json
import os
import socket
import subprocess
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

SKILL = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(os.path.dirname(SKILL)))
CASCADES = os.path.join(REPO, "docs", "cascades")
# `node.py prose()` refuses a body file outside the repo or under /tmp, so bodies land here.
COMMENT_DIR = os.path.join(REPO, "docs", "evidence", "dev-comments")
# The CHANNEL. One line per developer action; the orchestrator tails this and answers.
INBOX = os.path.join(os.environ.get("CASCADE_SCRATCH") or COMMENT_DIR, "board-inbox.jsonl")
# What the orchestrator wants looked at, oldest first. Written by `board.py ask`, cleared by an answer.
ASKS = os.path.join(COMMENT_DIR, "asks.json")

sys.path.insert(0, SKILL)
import advance  # noqa: E402

BUCKET_LABEL = {"seal": "SEAL", "lens_pair": "needs review", "decompose": "needs planning",
                "repair": "refuted — needs repair", "capped": "CAPPED — needs your call",
                "builder": "ready to build", "build_qa": "needs build review",
                "investigate": "question open", "stuck": "STUCK — needs your call"}
# Buckets that are a human's call, not an agent's. They sort first and carry the attention badge.
ATTENTION = ("stuck", "capped", "repair")


def cascade_dirs():
    return sorted(os.path.join(CASCADES, d) for d in os.listdir(CASCADES)
                  if os.path.isdir(os.path.join(CASCADES, d)))


def board(live_only=True):
    """{cascades: [{name, dir, counts, buckets: {bucket: [node]}}]} straight from advance.classify."""
    out = []
    for d in cascade_dirs():
        name = os.path.basename(d)
        # Cascades 00-30 are closed by developer ruling; they are history, not work.
        if live_only and name[:2].isdigit() and int(name[:2]) <= 30:
            continue
        recs = advance.load(d)
        if not recs:
            continue
        buckets = advance.classify(recs)
        rows = {}
        for bucket, items in buckets.items():
            for item in items:
                nid = item[0] if isinstance(item, (list, tuple)) else item
                rec = recs.get(nid, {})
                rows.setdefault(bucket, []).append({
                    "id": nid, "title": rec.get("title") or "", "kind": rec.get("kind") or "",
                    "status": rec.get("status") or "", "risky": bool(rec.get("risky")),
                    "why": item[1] if isinstance(item, (list, tuple)) and len(item) > 1
                    and isinstance(item[1], str) else "",
                    "comments": len(rec.get("comments") or []),
                })
        out.append({"name": name, "dir": d, "total": len(recs),
                    "attention": sum(len(rows.get(b, [])) for b in ATTENTION),
                    "buckets": rows})
    return {"cascades": out, "asks": asks(), "generated": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())}


def node(dirname, nid):
    """One node as `node.py show` projects it, plus its cascade dir — no hand-picked field list."""
    d = os.path.join(CASCADES, os.path.basename(dirname))
    r = subprocess.run([sys.executable, "-B", os.path.join(SKILL, "node.py"), "show", d, "--id", nid],
                       capture_output=True, text=True, cwd=REPO)
    if r.returncode != 0:
        return {"error": (r.stdout + r.stderr).strip()[-400:]}
    try:
        rec = json.loads(r.stdout)
    except ValueError:
        return {"error": "node.py show did not return JSON"}
    return {"dir": os.path.basename(d), "record": rec}


def asks():
    try:
        with open(ASKS, encoding="utf-8") as fh:
            return json.load(fh)
    except (OSError, ValueError):
        return []


def add_ask(dirname, nid, question):
    os.makedirs(COMMENT_DIR, exist_ok=True)
    items = [a for a in asks() if not (a["dir"] == dirname and a["id"] == nid)]
    items.append({"dir": dirname, "id": nid, "question": question,
                  "ts": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())})
    tmp = ASKS + ".tmp"
    with open(tmp, "w", encoding="utf-8") as fh:
        json.dump(items, fh, indent=2)
    os.replace(tmp, ASKS)
    return items


def drop_ask(dirname, nid):
    items = [a for a in asks() if not (a["dir"] == dirname and a["id"] == nid)]
    tmp = ASKS + ".tmp"
    with open(tmp, "w", encoding="utf-8") as fh:
        json.dump(items, fh, indent=2)
    os.replace(tmp, ASKS)


def notify(event):
    """One line on the channel. The orchestrator tails this file; nothing else reads it."""
    os.makedirs(os.path.dirname(INBOX), exist_ok=True)
    with open(INBOX, "a", encoding="utf-8") as fh:
        fh.write(json.dumps(event, ensure_ascii=False) + "\n")


def comment(dirname, nid, body, author="evan"):
    """Land a comment ON THE RECORD through node.py, then announce it. (ok, message)."""
    if not body.strip():
        return False, "empty comment"
    d = os.path.join(CASCADES, os.path.basename(dirname))
    os.makedirs(COMMENT_DIR, exist_ok=True)
    ts = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    path = os.path.join(COMMENT_DIR, f"{nid}-{ts.replace(':', '')}.md")
    with open(path, "w", encoding="utf-8") as fh:
        fh.write(body.rstrip() + "\n")
    r = subprocess.run([sys.executable, "-B", os.path.join(SKILL, "node.py"), "comment", d,
                        "--id", nid, "--author", author, "--ts", ts, "--body-file", path],
                       capture_output=True, text=True, cwd=REPO)
    msg = (r.stdout + r.stderr).strip()[-400:]
    if r.returncode == 0:
        drop_ask(os.path.basename(d), nid)
        notify({"ts": ts, "kind": "comment", "dir": os.path.basename(d), "id": nid,
                "author": author, "body": body.strip()})
    return r.returncode == 0, msg


PAGE = """<!doctype html><meta charset=utf-8><title>cascade board</title>
<meta name=viewport content="width=device-width,initial-scale=1">
<style>
:root{color-scheme:dark}
body{margin:0;font:15px/1.45 -apple-system,system-ui,sans-serif;background:#111;color:#eee}
header{position:sticky;top:0;background:#181818;padding:.6rem .8rem;border-bottom:1px solid #333;
 display:flex;gap:.6rem;align-items:center;flex-wrap:wrap}
input[type=search]{flex:1;min-width:8rem;padding:.45rem .6rem;border-radius:.4rem;border:1px solid #444;
 background:#222;color:#eee;font-size:16px}
.dies{font-size:.72rem;color:#888;width:100%}
main{padding:.6rem;display:grid;gap:.6rem;grid-template-columns:repeat(auto-fill,minmax(19rem,1fr))}
section{background:#1a1a1a;border:1px solid #2c2c2c;border-radius:.5rem;overflow:hidden}
h2{margin:0;padding:.45rem .6rem;font-size:.85rem;background:#222;display:flex;justify-content:space-between}
.b{padding:.35rem .6rem;font-size:.72rem;color:#9ad;text-transform:uppercase;letter-spacing:.04em}
.n{padding:.45rem .6rem;border-top:1px solid #262626;cursor:pointer}
.n:active{background:#242424}
.n .id{font-family:ui-monospace,Menlo,monospace;font-size:.8rem}
.n .t{color:#aaa;font-size:.8rem}
.risky{color:#f2b}.att{color:#fb0}.badge{background:#803;color:#fff;border-radius:1rem;padding:0 .5rem}
dialog{width:min(52rem,94vw);max-height:88vh;background:#151515;color:#eee;border:1px solid #444;
 border-radius:.6rem}
dialog h3{margin:.2rem 0 .6rem;font-family:ui-monospace,Menlo,monospace;font-size:.95rem}
pre{white-space:pre-wrap;word-break:break-word;font-size:.8rem;background:#101010;padding:.5rem;
 border-radius:.4rem;max-height:34vh;overflow:auto}
textarea{width:100%;min-height:7rem;font:15px/1.4 inherit;background:#222;color:#eee;border:1px solid #444;
 border-radius:.4rem;padding:.5rem}
button{font-size:1rem;padding:.5rem .9rem;border-radius:.4rem;border:1px solid #555;background:#2a2a2a;
 color:#eee}
button.go{background:#164;border-color:#2a7}
.msg{font-size:.8rem;color:#fb0;min-height:1.2em}
</style>
<header>
 <strong>cascade board</strong>
 <span id=asks class=att></span>
 <input type=search id=q placeholder="filter id, title, cascade">
 <button onclick=load()>refresh</button>
 <span class=dies>Scaffolding. Deleted when Hylla's own kanban reads these records, renders them and
  takes a comment back. One write route: a comment through node.py.</span>
</header>
<main id=main></main>
<dialog id=dlg><form method=dialog><button style=float:right>close</button></form>
 <h3 id=nid></h3><div id=nbody></div>
 <p><textarea id=body placeholder="your answer — lands as a comment on this node, and the orchestrator is notified"></textarea>
 <button class=go onclick=send()>comment</button> <span id=msg class=msg></span></p>
</dialog>
<script>
let DATA={cascades:[],asks:[]},CUR=null;
async function load(){DATA=await (await fetch('/api/board')).json();draw()}
function draw(){
 const q=document.getElementById('q').value.toLowerCase();
 const a=DATA.asks||[];
 document.getElementById('asks').textContent=a.length?('★ '+a.length+' waiting on you'):'';
 const m=document.getElementById('main');m.innerHTML='';
 for(const c of DATA.cascades){
  const keys=Object.keys(c.buckets||{});if(!keys.length)continue;
  const s=document.createElement('section');
  let h='<h2><span>'+c.name+'</span><span>'+(c.attention?'<span class=badge>'+c.attention+'</span> ':'')+c.total+' nodes</span></h2>';
  for(const k of keys.sort()){
   const rows=(c.buckets[k]||[]).filter(n=>!q||(n.id+' '+n.title+' '+c.name).toLowerCase().includes(q));
   if(!rows.length)continue;
   h+='<div class=b>'+(LABEL[k]||k)+' ('+rows.length+')</div>';
   for(const n of rows){
    const star=a.some(x=>x.id===n.id&&x.dir===c.name)?'★ ':'';
    h+='<div class=n onclick="open_('+JSON.stringify(c.name).replace(/"/g,'&quot;')+','+JSON.stringify(n.id).replace(/"/g,'&quot;')+')">'
     +'<div class="id '+(n.risky?'risky':'')+'">'+star+n.id+(n.comments?' <span class=t>('+n.comments+' comments)</span>':'')+'</div>'
     +'<div class=t>'+(n.title||n.why||'')+'</div></div>';
   }
  }
  s.innerHTML=h;m.appendChild(s);
 }
}
const LABEL=JSON.parse(document.currentScript?.dataset?.labels||'{}');
async function open_(dir,id){
 CUR={dir,id};document.getElementById('msg').textContent='';document.getElementById('body').value='';
 document.getElementById('nid').textContent=dir+' / '+id;
 document.getElementById('nbody').innerHTML='loading…';
 const r=await (await fetch('/api/node?dir='+encodeURIComponent(dir)+'&id='+encodeURIComponent(id))).json();
 document.getElementById('nbody').innerHTML=r.error?('<pre>'+r.error+'</pre>')
  :('<pre>'+JSON.stringify(r.record,null,1).replace(/[&<]/g,c=>c=='&'?'&amp;':'&lt;')+'</pre>');
 document.getElementById('dlg').showModal();
}
async function send(){
 const body=document.getElementById('body').value;
 const r=await (await fetch('/comment',{method:'POST',headers:{'content-type':'application/json'},
  body:JSON.stringify({...CUR,body})})).json();
 document.getElementById('msg').textContent=r.ok?'landed on the record — orchestrator notified':r.message;
 if(r.ok){document.getElementById('body').value='';load()}
}
document.getElementById('q').addEventListener('input',draw);
load();setInterval(load,20000);
</script>
"""


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def _send(self, code, body, ctype="application/json"):
        raw = body if isinstance(body, bytes) else body.encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", ctype + "; charset=utf-8")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def do_GET(self):
        u = urlparse(self.path)
        q = parse_qs(u.query)
        try:
            if u.path == "/":
                page = PAGE.replace("document.currentScript?.dataset?.labels||'{}'",
                                    json.dumps(json.dumps(BUCKET_LABEL)))
                return self._send(200, page, "text/html")
            if u.path == "/api/board":
                return self._send(200, json.dumps(board(live_only=q.get("all", ["0"])[0] != "1")))
            if u.path == "/api/node":
                return self._send(200, json.dumps(node(q.get("dir", [""])[0], q.get("id", [""])[0])))
            self._send(404, json.dumps({"error": "no such route"}))
        except Exception as e:  # a viewer that 500s silently is a viewer nobody trusts
            self._send(500, json.dumps({"error": f"{type(e).__name__}: {e}"}))

    def do_POST(self):
        if urlparse(self.path).path != "/comment":
            return self._send(404, json.dumps({"error": "the only write route is /comment"}))
        try:
            n = int(self.headers.get("Content-Length") or 0)
            payload = json.loads(self.rfile.read(n) or b"{}")
            ok, msg = comment(payload.get("dir", ""), payload.get("id", ""), payload.get("body", ""))
            self._send(200 if ok else 400, json.dumps({"ok": ok, "message": msg}))
        except Exception as e:
            self._send(500, json.dumps({"ok": False, "message": f"{type(e).__name__}: {e}"}))

    def log_message(self, format, *args):  # noqa: A002 — the base class names it `format`
        sys.stderr.write(f"{self.address_string()} {format % args}\n")


def lan_ip():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    try:
        s.connect(("192.0.2.1", 1))  # TEST-NET-1: routed nowhere, so nothing leaves the machine
        return s.getsockname()[0]
    except OSError:
        return "127.0.0.1"
    finally:
        s.close()


def main(argv):
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--port", type=int, default=8787)
    ap.add_argument("--lan", action="store_true", help="also answer on the local network (your phone)")
    ap.add_argument("ask", nargs="?", help="`ask <cascade-dir> <node-id> <question>` flags a node for the developer")
    ap.add_argument("rest", nargs="*")
    a = ap.parse_args(argv)
    if a.ask == "ask":
        if len(a.rest) < 3:
            print("usage: board.py ask <cascade-dir> <node-id> <question…>")
            return 2
        add_ask(a.rest[0], a.rest[1], " ".join(a.rest[2:]))
        print(f"flagged {a.rest[1]}")
        return 0
    host = "0.0.0.0" if a.lan else "127.0.0.1"
    srv = ThreadingHTTPServer((host, a.port), Handler)
    where = f"http://{lan_ip()}:{a.port}" if a.lan else f"http://127.0.0.1:{a.port}"
    print(f"cascade board on {where}   (ctrl-c to stop)")
    print(f"channel: {INBOX}")
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        print("\nstopped")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
