"""PF_P_RESOLUTION_MATRIX driver. Usage: python3 -B s4_matrix.py <pnpm_ver> <variant> [<variant>...] | all
Every variant is a disposable copy under ROOT/runs/<pnpm_ver>/<variant>[-<tag>]."""
import datetime, hashlib, json, os, re, shutil, subprocess, sys, time

ROOT = "/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/pfip"
REPO_APP = "/Users/evanschultz/Developer/hylla/hylla/main/app"
INPUTS = ["package.json", "pnpm-lock.yaml", "pnpm-workspace.yaml"]

def sha256(p):
    return hashlib.sha256(open(p, "rb").read()).hexdigest()

def sha256s(s):
    return hashlib.sha256(s.encode()).hexdigest()

def pm_field(ver):
    tgz = f"{ROOT}/bin/pnpm-{ver}.tgz"
    return f"pnpm@{ver}+sha512.{hashlib.sha512(open(tgz, 'rb').read()).hexdigest()}"

POLICY = "minimumReleaseAge: 4320\nminimumReleaseAgeStrict: true\n"
ALLOW = "allowBuilds:\n  esbuild: true\n  msgpackr-extract: false\n  msw: true\n"
OVR_CUR = "overrides:\n  react-grab: 0.1.48\n  react-doctor: 0.8.1\n  deslop-js: 0.8.1\n"
OVR_BUMP = "overrides:\n  react-grab: 0.2.0\n  react-doctor: 0.9.13\n"

# name -> (workspace yaml text or None=byte-copy of repo file, keep_repo_lock)
VARIANTS = {
    "V0-cur-allow":      (None, True),
    "V0-cur-noallow":    (POLICY + OVR_CUR, True),
    "V1-bump-allow":     (POLICY + OVR_BUMP + ALLOW, True),
    "V1-bump-noallow":   (POLICY + OVR_BUMP, True),
    "V2-none-allow":     (POLICY + ALLOW, True),
    "V2-none-noallow":   (POLICY, True),
    "F0-cur-allow-nolock":   (None, False),
    "F1-bump-allow-nolock":  (POLICY + OVR_BUMP + ALLOW, False),
    "F1-bump-noallow-nolock": (POLICY + OVR_BUMP, False),
    "F2-none-allow-nolock":  (POLICY + ALLOW, False),
    "F2-none-noallow-nolock": (POLICY, False),
}

def isolated_env():
    env = {k: v for k, v in os.environ.items() if not k.lower().startswith(("npm_", "pnpm_", "corepack_"))}
    h = f"{ROOT}/iso"
    for d in ["home", "pnpm-home", "store", "cache", "xdg/config", "xdg/cache", "xdg/data", "xdg/state", "tmp"]:
        os.makedirs(f"{h}/{d}", exist_ok=True)
    open(f"{h}/home/.npmrc", "a").close()
    env.update({
        "HOME": f"{h}/home",
        "PNPM_HOME": f"{h}/pnpm-home",
        "XDG_CONFIG_HOME": f"{h}/xdg/config",
        "XDG_CACHE_HOME": f"{h}/xdg/cache",
        "XDG_DATA_HOME": f"{h}/xdg/data",
        "XDG_STATE_HOME": f"{h}/xdg/state",
        "TMPDIR": f"{h}/tmp",
        "npm_config_userconfig": f"{h}/home/.npmrc",
        "npm_config_store_dir": f"{h}/store",
        "npm_config_cache_dir": f"{h}/cache",
        "npm_config_manage_package_manager_versions": "false",
        "COREPACK_ENABLE_NETWORK": "0",
        "CI": "true",
    })
    return env

KEY = r"('?)([^\s'][^']*?)\1"

def split_docs(text):
    docs, cur = [], []
    for ln in text.split("\n"):
        if ln == "---":
            if any(x.strip() for x in cur):
                docs.append("\n".join(cur))
            cur = []
        else:
            cur.append(ln)
    if any(x.strip() for x in cur):
        docs.append("\n".join(cur))
    return docs

def parse_doc(doc):
    out = {"lockfileVersion": None, "settings": {}, "overrides": {}, "packages": [], "snap": {}, "importer_react_scan": None, "pmdeps": {}}
    sec, cur_snap, in_imp_rs, in_pm = None, None, False, None
    for ln in doc.split("\n"):
        if ln and not ln.startswith(" "):
            m = re.match(r"^([A-Za-z]+):\s*(.*)$", ln)
            sec = m.group(1) if m else None
            if sec == "lockfileVersion":
                out["lockfileVersion"] = m.group(2).strip("'\"")
            continue
        if sec in ("settings", "overrides"):
            m = re.match(r"^  ([^\s:][^:]*):\s*(.*)$", ln)
            if m:
                out[sec][m.group(1).strip("'\"")] = m.group(2).strip("'\"")
        elif sec == "importers":
            if re.match(r"^      react-scan:\s*$", ln):
                in_imp_rs = True
            elif in_imp_rs:
                m = re.match(r"^\s+version:\s*(.*)$", ln)
                if m:
                    out["importer_react_scan"] = m.group(1)
                    in_imp_rs = False
            m = re.match(r"^      (\S+):\s*$", ln)
            if m and ln.startswith("      ") and not ln.startswith("       "):
                in_pm = m.group(1)
            m = re.match(r"^        (specifier|version):\s*(.*)$", ln)
            if m and in_pm == "pnpm":
                out["pmdeps"][m.group(1)] = m.group(2)
        elif sec == "packages":
            m = re.match(r"^  " + KEY + r":\s*$", ln)
            if m:
                out["packages"].append(m.group(2))
        elif sec == "snapshots":
            m = re.match(r"^  " + KEY + r":\s*(\{\})?$", ln)
            if m:
                cur_snap = m.group(2)
                out["snap"][cur_snap] = {}
                continue
            m = re.match(r"^      " + KEY + r":\s*(.+)$", ln)
            if m and cur_snap is not None:
                out["snap"][cur_snap][m.group(2)] = m.group(3).strip("'\"")
    return out

def parse_lock(path):
    if not os.path.exists(path):
        return None
    docs = split_docs(open(path).read())
    return {"doc_count": len(docs), "env_docs": [parse_doc(d) for d in docs[:-1]], "project": parse_doc(docs[-1]), "project_text": docs[-1]}

WATCH = ["react-scan", "react-grab", "@react-grab/cli", "react-doctor", "deslop-js", "bippy", "oxc-parser", "oxlint-plugin-react-doctor", "esbuild", "msw", "msgpackr-extract"]

def pkg_name(key):
    at = key.rfind("@")
    return key[:at] if at > 0 else key

def summarize(lock, base_pkgs, repo_text):
    if lock is None:
        return {"lock": "ABSENT"}
    parsed = lock["project"]
    pk = parsed["packages"]
    names = {}
    for k in pk:
        names.setdefault(pkg_name(k), []).append(k[len(pkg_name(k)) + 1:])
    pick = lambda pref, keep: {k: {d: v[d] for d in v if d in keep} for k, v in parsed["snap"].items() if k.startswith(pref)}
    added = sorted(set(pk) - set(base_pkgs))
    removed = sorted(set(base_pkgs) - set(pk))
    return {
        "doc_count": lock["doc_count"],
        "env_doc_packageManagerDependencies": [e["pmdeps"] for e in lock["env_docs"]],
        "env_doc_packages": [e["packages"] for e in lock["env_docs"]],
        "project_doc_sha256": sha256s(lock["project_text"]),
        "project_doc_identical_to_repo_lock": lock["project_text"].strip("\n") == repo_text.strip("\n"),
        "lockfileVersion": parsed["lockfileVersion"],
        "settings": parsed["settings"],
        "overrides": parsed["overrides"],
        "importer_react_scan": parsed["importer_react_scan"],
        "packages_count": len(pk),
        "snapshots_count": len(parsed["snap"]),
        "watch": {n: names.get(n, []) for n in WATCH},
        "react_scan_snapshot_deps": pick("react-scan@", ("react-grab", "react-doctor", "bippy")),
        "react_doctor_snapshot_deps": pick("react-doctor@", ("deslop-js", "bippy", "oxc-parser", "oxlint-plugin-react-doctor")),
        "react_grab_snapshot_deps": pick("react-grab@", ("bippy", "@react-grab/cli")),
        "deslop_snapshot_deps": pick("deslop-js@", ("oxc-parser",)),
        "added_vs_repo_lock": len(added),
        "removed_vs_repo_lock": len(removed),
        "added_list": added,
        "removed_list": removed,
    }

def run(ver, variant, tag=""):
    ws, keep_lock = VARIANTS[variant]
    d = f"{ROOT}/runs/{ver}/{variant}{tag}"
    if os.path.exists(d):
        shutil.rmtree(d)
    os.makedirs(d)
    for f in INPUTS:
        if f == "pnpm-lock.yaml" and not keep_lock:
            continue
        shutil.copyfile(f"{REPO_APP}/{f}", f"{d}/{f}")
    pj_text = open(f"{d}/package.json").read()
    old = re.findall(r'"packageManager": "[^"]+"', pj_text)
    assert len(old) == 1, old
    pj_text = pj_text.replace(old[0], f'"packageManager": "{pm_field(ver)}"')
    open(f"{d}/package.json", "w").write(pj_text)
    if ws is not None:
        open(f"{d}/pnpm-workspace.yaml", "w").write(ws)
    in_hash = {f: (sha256(f"{d}/{f}") if os.path.exists(f"{d}/{f}") else None) for f in INPUTS}
    exe = f"{ROOT}/bin/exe-{ver}/package/pnpm"
    argv = [exe, "--dir", d, "install", "--lockfile-only", "--ignore-scripts"]
    start = datetime.datetime.now(datetime.timezone.utc).isoformat()
    t0 = time.time()
    p = subprocess.run(argv, env=isolated_env(), cwd=d, capture_output=True, text=True, timeout=1200)
    el = round(time.time() - t0, 1)
    lock = f"{d}/pnpm-lock.yaml"
    rec = {
        "pnpm_version": ver, "pnpm_exe": exe, "pnpm_exe_sha256": sha256(exe), "variant": variant + tag, "dir": d,
        "argv": argv, "start_utc": start, "elapsed_s": el, "exit": p.returncode, "input_sha256": in_hash,
        "workspace_yaml": open(f"{d}/pnpm-workspace.yaml").read(), "packageManager": pm_field(ver),
        "stdout": p.stdout, "stderr": p.stderr,
        "result_lock_sha256": sha256(lock) if os.path.exists(lock) else None,
        "lock_changed_vs_repo": (sha256(lock) != sha256(f"{REPO_APP}/pnpm-lock.yaml")) if os.path.exists(lock) else None,
    }
    repo_text = open(f"{REPO_APP}/pnpm-lock.yaml").read()
    base = parse_lock(f"{REPO_APP}/pnpm-lock.yaml")["project"]["packages"]
    rec["repo_lock_packages_count"] = len(base)
    rec["parsed"] = summarize(parse_lock(lock), base, repo_text)
    json.dump(rec, open(f"{ROOT}/runs/{ver}/{variant}{tag}.json", "w"), indent=1)
    return rec

def show(rec):
    print("=" * 100)
    print("VARIANT", rec["variant"], "| pnpm", rec["pnpm_version"], "| exe sha256", rec["pnpm_exe_sha256"])
    print("ARGV", " ".join(rec["argv"]))
    print("START", rec["start_utc"], "ELAPSED_S", rec["elapsed_s"], "EXIT", rec["exit"])
    print("INPUT_SHA256", json.dumps(rec["input_sha256"]))
    print("WORKSPACE_YAML <<<\n" + rec["workspace_yaml"] + ">>>")
    print("STDOUT <<<\n" + rec["stdout"][-6000:] + ">>>")
    print("STDERR <<<\n" + rec["stderr"][-6000:] + ">>>")
    print("RESULT_LOCK_SHA256", rec["result_lock_sha256"], "CHANGED_VS_REPO", rec["lock_changed_vs_repo"], "REPO_LOCK_PACKAGES", rec["repo_lock_packages_count"])
    p = dict(rec["parsed"])
    al, rl = p.pop("added_list", []), p.pop("removed_list", [])
    p.pop("env_doc_packages", None)
    print("PARSED", json.dumps(p))
    print("ADDED_VS_REPO_LOCK(first 120)", al[:120])
    print("REMOVED_VS_REPO_LOCK(first 120)", rl[:120])

if __name__ == "__main__":
    ver = sys.argv[1]
    names = list(VARIANTS) if sys.argv[2] == "all" else sys.argv[2:]
    tag = os.environ.get("PFIP_TAG", "")
    for n in names:
        show(run(ver, n, tag))
