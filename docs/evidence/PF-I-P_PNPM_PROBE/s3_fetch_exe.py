import base64, hashlib, json, os, sys, tarfile, urllib.request, stat, platform

ROOT = "/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/pfip"
ver = sys.argv[1]
name = "@pnpm/exe.darwin-arm64"
print("HOST", platform.system(), platform.machine())
req = urllib.request.Request(f"https://registry.npmjs.org/@pnpm%2Fexe.darwin-arm64/{ver}", headers={"User-Agent": "pfip-probe", "Accept": "application/json"})
with urllib.request.urlopen(req, timeout=60) as r:
    vd = json.load(r)
dist = vd["dist"]
print("NAME", vd["name"], vd["version"])
print("TARBALL", dist["tarball"])
print("INTEGRITY_EXPECTED", dist["integrity"])
print("SIGNATURES", json.dumps(dist.get("signatures")))
print("ATTESTATIONS", json.dumps(dist.get("attestations")))
req = urllib.request.Request(dist["tarball"], headers={"User-Agent": "pfip-probe"})
with urllib.request.urlopen(req, timeout=300) as r:
    data = r.read()
got = "sha512-" + base64.b64encode(hashlib.sha512(data).digest()).decode()
print("INTEGRITY_GOT     ", got)
print("BYTES", len(data), "SHA256", hashlib.sha256(data).hexdigest())
if got != dist["integrity"]:
    print("INTEGRITY MISMATCH - refusing")
    sys.exit(3)
print("INTEGRITY_MATCH True")
dest = f"{ROOT}/bin/exe-{ver}"
tgz = f"{ROOT}/bin/pnpm-exe.darwin-arm64-{ver}.tgz"
open(tgz, "wb").write(data)
os.makedirs(dest, exist_ok=True)
with tarfile.open(tgz) as t:
    print("ENTRIES", t.getnames())
    t.extractall(dest, filter="data")
exe = f"{dest}/package/pnpm"
if os.path.exists(exe):
    os.chmod(exe, os.stat(exe).st_mode | stat.S_IXUSR)
    print("EXE", exe, "SHA256", hashlib.sha256(open(exe, "rb").read()).hexdigest(), "SIZE", os.path.getsize(exe))
else:
    print("EXE MISSING; listing", os.listdir(f"{dest}/package"))
