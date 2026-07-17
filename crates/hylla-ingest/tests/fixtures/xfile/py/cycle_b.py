"""xfile py fixture: import cycle half B (B imports A)."""
from .cycle_a import alpha


def beta():
    return 2
