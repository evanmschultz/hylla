"""Draft only: attribute debug files to the archive's observed Cargo units."""

from collections import Counter
import json
from pathlib import Path
import re
import sys
import tomllib


def manifest(folder):
    return tomllib.loads((folder / 'Cargo.toml').read_text())


workspace = {manifest(folder)['package']['name']
             for pattern in manifest(Path('.'))['workspace']['members']
             for folder in Path('.').glob(pattern) if (folder / 'Cargo.toml').is_file()}
observations = Path(sys.argv[1]).read_text().splitlines()
used = set(observations)
debug = Path('target/debug')
units = {}
profiles = {}
for folder in (debug / '.fingerprint').iterdir():
    name, _, key = folder.name.rpartition('-')
    if not re.fullmatch('[0-9a-f]{16}', key):
        continue
    records = sorted(folder.glob('*.json'))
    kind = 'unknown'
    if len(records) == 1:
        record = records[0]
        kind = record.stem.split('-')[0]
        if record.stem.startswith(('build-script-', 'run-build-script-')):
            kind = 'build-script'
        elif name == 'hylla-foundation' and record.stem == 'test-integration-test-it':
            kind = 'foundation-it'
        try:
            meta = json.loads(record.read_bytes())
            profiles[key] = (name, record.stem, meta.get('profile'), str(meta.get('features')))
        except ValueError:
            pass
    units[key] = ('used' if folder.name in used else 'unused',
                  'workspace' if name in workspace else 'dependency', kind)

# Count a hardlink once, preferring its hashed deps/ or build/ entry to a top-level alias.
seen = set()
sizes = Counter()
folders = Counter()
for root in sorted(debug.iterdir(), key=lambda p: p.name not in ('deps', 'build', '.fingerprint')):
    for file in root.rglob('*') if root.is_dir() else [root]:
        if file.is_symlink() or not file.is_file():
            continue
        stat = file.stat()
        inode = stat.st_dev, stat.st_ino
        if inode in seen:
            continue
        seen.add(inode)
        folders[root.name if root.is_dir() else 'top-level'] += stat.st_size
        entry = file.relative_to(debug).parts
        match = re.search(r'-([0-9a-f]{16})(?:\.|$)', entry[1]) if len(entry) > 1 else None
        key = match[1] if match and match[1] in units else 'unattributed'
        sizes[key] += stat.st_size

print('observations', len(observations), 'unique', len(used), 'matched',
      sum(group[0] == 'used' for group in units.values()))
print('debug folder bytes', dict(folders))
print('total bytes', sum(sizes.values()), 'unattributed', sizes['unattributed'])
print('status owner kind units bytes GiB')
counts = Counter(units.values())
for group in sorted(counts):
    size = sum(sizes[key] for key, value in units.items() if value == group)
    print(*group, counts[group], size, round(size / 2**30, 3))
active = {p for k, p in profiles.items() if units[k][0] == 'used'}
for status in ('used', 'unused'):
    keys = [k for k, group in units.items() if group[0] == status]
    print(status, 'bytes', sum(sizes[k] for k in keys))
    if status == 'unused':
        print('unused with same package/target/profile/features as used, bytes',
              sum(sizes[k] for k in keys if profiles.get(k) in active))
print('archive units (Cargo fingerprint directories)')
for unit in sorted(used):
    print(unit)
