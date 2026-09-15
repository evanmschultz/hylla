import base64, hashlib, json, os, sys, tarfile, urllib.request

ROOT = "/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/pfip"
reg = json.load(open(f"{ROOT}/s1_registry.json"))
ver = sys.argv[1]
meta = reg["pkgs"]["pnpm"]["versions"][ver]
url, integrity = meta["tarball"], meta["integrity"]
dest_tgz = f"{ROOT}/bin/pnpm-{ver}.tgz"
dest_dir = f"{ROOT}/bin/pnpm-{ver}"
req = urllib.request.Request(url, headers={"User-Agent": "pfip-probe"})
with urllib.request.urlopen(req, timeout=180) as r:
    data = r.read()
got = "sha512-" + base64.b64encode(hashlib.sha512(data).digest()).decode()
print("URL", url)
print("BYTES", len(data))
print("SHA256", hashlib.sha256(data).hexdigest())
print("INTEGRITY_EXPECTED", integrity)
print("INTEGRITY_GOT     ", got)
if got != integrity:
    print("INTEGRITY MISMATCH - refusing to extract")
    sys.exit(3)
print("INTEGRITY_MATCH True")
with open(dest_tgz, "wb") as f:
    f.write(data)
os.makedirs(dest_dir, exist_ok=True)
with tarfile.open(dest_tgz) as t:
    names = t.getnames()
    t.extractall(dest_dir, filter="data")
print("ENTRIES", len(names))
for n in names[:40]:
    print("  ", n)
pj = json.load(open(f"{dest_dir}/package/package.json"))
print("PKG name/version", pj.get("name"), pj.get("version"))
print("PKG bin", pj.get("bin"))
print("PKG optionalDependencies", pj.get("optionalDependencies"))
print("PKG scripts", pj.get("scripts"))
print("PKG engines", pj.get("engines"))
