"""Independent checks on result locks: V1-vs-V2 equivalence, 72h age of every resolved package@version,
install-script presence (W6-W8 population), direct-dependency drift, added-package inventory."""
import concurrent.futures as cf, datetime, json, re, sys, urllib.request
sys.path.insert(0, "/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/pfip")
import s4_matrix as m

R = m.ROOT + "/runs/12.3.4"
sel = sys.argv[1] if len(sys.argv) > 1 else "V2-none-noallow"
now = datetime.datetime.now(datetime.timezone.utc)
cut = now - datetime.timedelta(hours=72)
print("NOW", now.isoformat(), "CUTOFF", cut.isoformat(), "SELECTED", sel)

def text(v):
    return open(f"{R}/{v}/pnpm-lock.yaml").read()

v1 = text("V1-bump-noallow")
v1_stripped = v1.replace("overrides:\n  react-grab: 0.2.0\n  react-doctor: 0.9.13\n\n", "", 1)
print("V1_OVERRIDE_BLOCK_REPLACED", v1_stripped != v1)
print("V1_MINUS_OVERRIDES_EQUALS_V2", v1_stripped == text("V2-none-noallow"))
print("F1_MINUS_OVERRIDES_EQUALS_F2", text("F1-bump-noallow-nolock").replace("overrides:\n  react-grab: 0.2.0\n  react-doctor: 0.9.13\n\n", "", 1) == text("F2-none-noallow-nolock"))

def importer_versions(t):
    doc = m.split_docs(t)[-1]
    out, cur, in_imp = {}, None, False
    for ln in doc.split("\n"):
        if ln.startswith("importers:"):
            in_imp = True; continue
        if in_imp and ln and not ln.startswith(" "):
            break
        mm = re.match(r"^      ('?)([^\s'][^']*?)\1:\s*$", ln)
        if in_imp and mm:
            cur = mm.group(2); continue
        mm = re.match(r"^        version:\s*(\S+)", ln)
        if in_imp and mm and cur:
            out[cur] = mm.group(1).split("(")[0]
    return out

repo = open(m.REPO_APP + "/pnpm-lock.yaml").read()
ri, si = importer_versions(repo), importer_versions(text(sel))
print("DIRECT_IMPORTERS repo", len(ri), "selected", len(si))
drift = {k: (ri.get(k), si.get(k)) for k in sorted(set(ri) | set(si)) if ri.get(k) != si.get(k)}
print("DIRECT_DRIFT", json.dumps(drift))

lock = m.parse_lock(f"{R}/{sel}/pnpm-lock.yaml")
keys = set(lock["project"]["packages"])
for e in lock["env_docs"]:
    keys |= set(e["packages"])
names = sorted({m.pkg_name(k) for k in keys})
print("SELECTED_KEYS", len(keys), "NAMES", len(names))

def fetch(n):
    url = "https://registry.npmjs.org/" + n.replace("/", "%2F")
    for attempt in range(3):
        try:
            req = urllib.request.Request(url, headers={"User-Agent": "pfip-probe", "Accept": "application/json"})
            with urllib.request.urlopen(req, timeout=90) as r:
                d = json.load(r)
            return n, {"time": d.get("time", {}), "vers": {v: {"hasInstallScript": bool(vd.get("scripts", {}).keys() & {"preinstall", "install", "postinstall"}), "deprecated": vd.get("deprecated")} for v, vd in d.get("versions", {}).items()}}, None
        except Exception as ex:
            err = repr(ex)
    return n, None, err

meta, errs = {}, {}
with cf.ThreadPoolExecutor(16) as ex:
    for n, d, e in ex.map(fetch, names):
        if d is None:
            errs[n] = e
        else:
            meta[n] = d
print("FETCH_OK", len(meta), "FETCH_ERR", len(errs), json.dumps(errs)[:2000])

young, missing, scripts, ages = [], [], [], []
for k in sorted(keys):
    n = m.pkg_name(k); v = k[len(n) + 1:]
    if n not in meta or v not in meta[n]["time"]:
        missing.append(k); continue
    t = datetime.datetime.fromisoformat(meta[n]["time"][v].replace("Z", "+00:00"))
    ages.append(((now - t).total_seconds() / 3600, k))
    if t > cut:
        young.append((k, meta[n]["time"][v]))
    if meta[n]["vers"].get(v, {}).get("hasInstallScript"):
        scripts.append(k)
ages.sort()
print("AGE_CHECKED", len(ages), "MISSING_TIME", missing)
print("YOUNGER_THAN_72H", young)
print("YOUNGEST_5", [(round(a, 1), k) for a, k in ages[:5]])
print("INSTALL_SCRIPT_PACKAGES", scripts)
print("ALLOWBUILDS_TARGETS_PRESENT", [k for k in keys if m.pkg_name(k) in ("esbuild", "msw", "msgpackr-extract")])

base = set(m.parse_lock(m.REPO_APP + "/pnpm-lock.yaml")["project"]["packages"])
added = sorted(set(lock["project"]["packages"]) - base)
print("ADDED_PROJECT_PACKAGES", len(added))
for k in added:
    n = m.pkg_name(k); v = k[len(n) + 1:]
    print("   ADDED", k, meta.get(n, {}).get("time", {}).get(v))
print("ADDED_ENV_DOC_PACKAGES", sorted(set().union(*[set(e["packages"]) for e in lock["env_docs"]])))

# control: the same age oracle must flag a known-young key
ctl = "zod@4.6.2"
t = datetime.datetime.fromisoformat(meta.get("zod", {}).get("time", {}).get("4.6.2", "2000-01-01T00:00:00Z").replace("Z", "+00:00")) if "zod" in meta else None
print("ORACLE_POSITIVE_CONTROL zod@4.6.2 young=", (t > cut) if t else "zod-not-fetched")
