#!/usr/bin/env bash
# These pages are only built to check warnings. Rewriting their old search index
# costs time and memory; nothing browses it, and Cargo does not need it for freshness.
set -eu
python3 -I - <<'PY'
from pathlib import Path
import shutil

index = Path('target/doc/search.index')
if index.is_symlink():
    raise SystemExit('unexpected symlink at rustdoc search index')
if not index.exists():
    print('Rustdoc search index: absent (0 bytes, 0 files)')
else:
    sizes = [p.stat().st_size for p in index.rglob('*') if not p.is_symlink() and p.is_file()]
    print(f'Rustdoc search index: {sum(sizes)} bytes, {len(sizes)} files', flush=True)
    shutil.rmtree(index)
PY
