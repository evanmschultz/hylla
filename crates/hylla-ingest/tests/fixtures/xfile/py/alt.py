"""xfile py fixture: same-name `helper` in a DIFFERENT module — resolution must
select by import path, never collapse onto this distractor."""


def helper():
    return 99
