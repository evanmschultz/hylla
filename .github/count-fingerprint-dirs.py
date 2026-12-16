"""Count Cargo fingerprint directories without opening their contents or following links."""
from pathlib import Path
import re
import sys

HASH = re.compile('[0-9a-f]{16}')


def directory(path):
    return not path.is_symlink() and path.is_dir()


def children(parent):
    if directory(parent):
        yield from (child for child in parent.iterdir() if directory(child))


def count(target, package=None):
    total = 0
    for profile in children(target):
        for entry in children(profile / '.fingerprint'):
            name, _, digest = entry.name.rpartition('-')
            if name and HASH.fullmatch(digest) and package in (None, name):
                total += 1
        for crate in children(profile / 'build'):
            if package in (None, crate.name):
                total += sum(1 for unit in children(crate)
                             if HASH.fullmatch(unit.name) and directory(unit / 'fingerprint'))
    return total


if __name__ == '__main__':
    try:
        print(count(Path('target'), *sys.argv[1:]))
    except OSError:
        sys.exit('could not count fingerprint directories')
