"""xfile py fixture: import cycle half A (A imports B)."""
from .cycle_b import beta


def alpha():
    return beta() + 1
