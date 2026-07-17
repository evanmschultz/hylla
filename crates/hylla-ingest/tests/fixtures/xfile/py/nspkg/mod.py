"""xfile py fixture: a module inside a namespace package (deliberately NO
sibling __init__.py) — the package may be split across sys.path entries, so a
static resolver cannot assert this is the sole provider."""


def thing():
    return 7
