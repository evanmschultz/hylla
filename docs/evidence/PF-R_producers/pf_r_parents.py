import json, re, urllib.request, concurrent.futures as cf, datetime, hashlib
OUT = "/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/"
LOCK = "/Users/evanschultz/Developer/hylla/hylla/main/app/pnpm-lock.yaml"
d = json.load(open(OUT + "pf_r_ledger.json"))
meta = json.load(open(OUT + "pf_r_npm_meta.json"))
now = datetime.datetime.fromisoformat(d["verified_utc"]); cutoff = datetime.datetime.fromisoformat(d["cutoff_utc"])
OVERRIDES = {"react-grab": "0.1.48", "react-doctor": "0.8.1", "deslop-js": "0.8.1"}

def split_key(k):
    k = k.split("(")[0]
    at = k.find("@", 1) if k.startswith("@") else k.find("@")
    return k[:at], k[at + 1:]

# parse snapshots: parent -> children (name, resolved)
lines = open(LOCK).read().split("\n")
sec = None; parent = None; sub = None
edges = []  # (parent_name, parent_ver, child_name, child_ver, kind)
for ln in lines:
    if re.match(r"^[a-z]+:", ln):
        sec = ln.split(":")[0]; continue
    if sec != "snapshots":
        continue
    m = re.match(r"^  '?([^']+?)'?:\s*(\{\})?$", ln)
    if m and not ln.startswith("   "):
        parent = split_key(m.group(1)); sub = None; continue
    m = re.match(r"^    (dependencies|optionalDependencies|transitivePeerDependencies):$", ln)
    if m:
        sub = m.group(1); continue
    m = re.match(r"^      '?([^':]+)'?: (.+)$", ln)
    if m and sub in ("dependencies", "optionalDependencies") and parent:
        cv = m.group(2).split("(")[0]
        if cv.startswith("link:"):
            continue
        edges.append((parent[0], parent[1], m.group(1), cv, sub))

def fetch(name):
    url = "https://registry.npmjs.org/" + (name.replace("/", "%2F"))
    for _ in range(4):
        try:
            req = urllib.request.Request(url, headers={"Accept": "application/vnd.npm.install-v1+json"})
            with urllib.request.urlopen(req, timeout=60) as r:
                return name, json.load(r)
        except Exception as e:
            err = repr(e)
    return name, {"error": err}

parents_needed = sorted({e[0] for e in edges})
ranges = {}
with cf.ThreadPoolExecutor(16) as ex:
    for name, doc in ex.map(fetch, parents_needed):
        if "error" in doc:
            ranges[name] = {"error": doc["error"]}; continue
        ranges[name] = {v: {**(vd.get("dependencies") or {}), **(vd.get("optionalDependencies") or {})} for v, vd in doc.get("versions", {}).items()}

SEM = re.compile(r"^v?(\d+)(?:\.(\d+|[xX*]))?(?:\.(\d+|[xX*]))?(?:-([0-9A-Za-z.-]+))?(?:\+\S+)?$")
def pv(v):
    m = re.match(r"^(\d+)\.(\d+)\.(\d+)", v); return (int(m[1]), int(m[2]), int(m[3]))
def comparators(part):
    part = part.strip()
    if part in ("", "*", "x", "X", "latest"):
        return [(">=", (0, 0, 0))]
    m = re.match(r"^(\S+)\s+-\s+(\S+)$", part)
    if m:
        lo = comparators(m.group(1)); hi = xr(m.group(2), upper=True)
        return [(">=", lo[0][1])] + hi
    out = []
    for tok in re.findall(r"(?:\^|~|>=|<=|>|<|=)?\s*[v\dxX*][^\s]*", part):
        tok = tok.replace(" ", "")
        op = re.match(r"^(\^|~|>=|<=|>|<|=)?", tok).group(1) or ""
        ver = tok[len(op):]
        m = SEM.match(ver)
        if not m:
            raise ValueError("unparsed " + tok)
        M = int(m[1]); mi = m[2]; pa = m[3]
        wild_mi = mi is None or mi in "xX*"; wild_pa = pa is None or (pa in "xX*")
        mi_i = 0 if wild_mi else int(mi); pa_i = 0 if wild_pa else int(pa)
        base = (M, mi_i, pa_i)
        if op == "^":
            if M > 0 or wild_mi: up = (M + 1, 0, 0)
            elif mi_i > 0 or wild_pa: up = (0, mi_i + 1, 0)
            else: up = (0, 0, pa_i + 1)
            out += [(">=", base), ("<", up)]
        elif op == "~":
            up = (M + 1, 0, 0) if wild_mi else (M, mi_i + 1, 0)
            out += [(">=", base), ("<", up)]
        elif op in ("", "="):
            if wild_mi: out += [(">=", base), ("<", (M + 1, 0, 0))]
            elif wild_pa: out += [(">=", base), ("<", (M, mi_i + 1, 0))]
            else: out += [("=", base)]
        elif op in (">", ">="):
            out += [(op, base)]
        elif op == "<":
            out += [("<", base)]
        elif op == "<=":
            if wild_mi: out += [("<", (M + 1, 0, 0))]
            elif wild_pa: out += [("<", (M, mi_i + 1, 0))]
            else: out += [("<=", base)]
    return out
def xr(ver, upper=False):
    m = SEM.match(ver); M = int(m[1])
    if m[2] is None or m[2] in "xX*": return [("<", (M + 1, 0, 0))]
    if m[3] is None or m[3] in "xX*": return [("<", (M, int(m[2]) + 1, 0))]
    return [("<=", (M, int(m[2]), int(m[3])))]
def sat(v, rng):
    if rng.startswith("npm:"):
        rng = rng.rsplit("@", 1)[1]
    if rng.startswith(("workspace:", "link:", "file:", "git", "http")):
        return None
    a = pv(v)
    for alt in rng.split("||"):
        cs = comparators(alt)
        ok = all({">=": a >= b, ">": a > b, "<": a < b, "<=": a <= b, "=": a == b}[op] for op, b in cs)
        if ok: return True
    return False

direct = {name: spec for _, name, spec, _ in d["direct"]}
par_of = {}
for pn, pvv, cn, cv, kind in edges:
    par_of.setdefault((cn, cv), []).append((pn, pvv, kind))

def iso(t): return datetime.datetime.fromisoformat(t.replace("Z", "+00:00"))
unparsed = []
for r in d["rows"]:
    n, cur = r["name"], r["cur"]
    ps = par_of.get((n, cur), [])
    cons = []
    if n in direct:
        cons.append(("importer:app", direct[n]))
    for pn, pvv, kind in ps:
        rg = (ranges.get(pn) or {}).get(pvv, {}).get(n) if isinstance(ranges.get(pn), dict) else None
        if rg is None:
            cons.append((pn + "@" + pvv, "UNKNOWN-RANGE"))
        else:
            cons.append((pn + "@" + pvv, rg))
    r["parents"] = cons
    times = meta[n]["time"]; dep = meta[n]["deprecated"]
    stables = [v for v in times if v not in ("created", "modified", "unpublished") and re.match(r"^\d+\.\d+\.\d+$", v)]
    elig = sorted([v for v in stables if iso(times[v]) <= cutoff and not dep.get(v)], key=pv)
    best = None; blocked_by = []
    try:
        fits = [v for v in elig if all((rg == "UNKNOWN-RANGE") or sat(v, rg) is not False for _, rg in cons)]
        best = fits[-1] if fits else None
        if r.get("cand_any") and best != r["cand_any"]:
            blocked_by = [(p, rg) for p, rg in cons if rg != "UNKNOWN-RANGE" and sat(r["cand_any"], rg) is False]
    except Exception as e:
        unparsed.append((n, cur, repr(e), cons)); r["range_error"] = repr(e)
    r["cand_under_parents"] = best
    r["cand_under_parents_time"] = times.get(best) if best else None
    r["blocked_by"] = blocked_by
    if n in OVERRIDES:
        r["disp2"] = "OVERRIDE-PINNED"
    elif r["disp"] == "PRERELEASE":
        r["disp2"] = "PRERELEASE-NO-STABLE-LINE" if not best or pv(best) < pv(cur.split("-")[0]) else "PRERELEASE"
    elif r["disp"] == "CURRENT":
        r["disp2"] = "CURRENT"
    elif best and pv(best) > pv(cur):
        r["disp2"] = "REFRESHABLE-UNDER-PARENTS" if n not in direct else "BUMP-WITHIN-SPEC"
    elif best and pv(best) == pv(cur):
        r["disp2"] = "PARENT-BLOCKED" if n not in direct else "SPEC-BLOCKED"
    elif best is None and r.get("cand_any") is None:
        r["disp2"] = "NO-ELIGIBLE-STABLE"
    else:
        r["disp2"] = "PARENT-BLOCKED" if n not in direct else "SPEC-BLOCKED"
    r["direct"] = n in direct
    if r.get("cur_adv"):
        r["disp2"] = "SECURITY-" + r["disp2"]

json.dump(d, open(OUT + "pf_r_ledger2.json", "w"), indent=1)
from collections import Counter
print("edges", len(edges), "parents fetched", len(parents_needed), "fetch errors", sum(1 for v in ranges.values() if "error" in v))
print("unparsed ranges", len(unparsed)); [print("  ", u) for u in unparsed[:20]]
print("UNKNOWN-RANGE rows", sum(1 for r in d["rows"] if any(rg == "UNKNOWN-RANGE" for _, rg in r["parents"])))
print("orphans (no parent, not direct)", [(r["name"], r["cur"]) for r in d["rows"] if not r["parents"]])
print(Counter(r["disp2"] for r in d["rows"]))
print(Counter((r["direct"], r["disp2"]) for r in d["rows"]))
