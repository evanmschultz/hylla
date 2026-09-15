"""Normalized mutual information (arithmetic-mean normalization), dependency-free."""
import math
from collections import Counter


def nmi(a, b):
    keys = sorted(a)
    n = len(keys)
    ca, cb = Counter(a[k] for k in keys), Counter(b[k] for k in keys)
    cab = Counter((a[k], b[k]) for k in keys)
    h = lambda c: -sum(v / n * math.log(v / n) for v in c.values())
    mi = sum(v / n * math.log((v / n) / ((ca[x] / n) * (cb[y] / n))) for (x, y), v in cab.items())
    ha, hb = h(ca), h(cb)
    return 1.0 if ha == 0 and hb == 0 else (0.0 if ha == 0 or hb == 0 else 2 * mi / (ha + hb))
