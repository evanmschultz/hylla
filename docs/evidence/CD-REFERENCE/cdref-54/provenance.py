"""Bind the executed infomap core to the registry-pinned wheel. In-memory only; writes no files."""
import hashlib
import io
import json
import pathlib
import urllib.request
import zipfile

import infomap

WHEEL = "infomap-2.15.1-cp314-cp314-macosx_15_0_arm64.whl"
meta = json.load(urllib.request.urlopen("https://pypi.org/pypi/infomap/2.15.1/json"))
f = next(u for u in meta["urls"] if u["filename"] == WHEEL)
blob = urllib.request.urlopen(f["url"]).read()
print("wheel_url", f["url"])
print("wheel_sha256_registry", f["digests"]["sha256"])
print("wheel_sha256_downloaded", hashlib.sha256(blob).hexdigest())
z = zipfile.ZipFile(io.BytesIO(blob))
pkg = pathlib.Path(infomap.__file__).parent
for name in sorted(n for n in z.namelist() if n.endswith((".so", ".dylib"))):
    in_wheel = hashlib.sha256(z.read(name)).hexdigest()
    installed = pkg.parent / name
    got = hashlib.sha256(installed.read_bytes()).hexdigest() if installed.exists() else "MISSING"
    print(name, "wheel", in_wheel, "executed", got, "MATCH" if in_wheel == got else "DIFFER")
print("infomap.__version__", infomap.__version__)
