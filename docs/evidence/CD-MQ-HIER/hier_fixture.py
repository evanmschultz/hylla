"""Feasibility probe: hierarchical map equation (Rosvall & Bergstrom 2011, undirected flow)
on a 2x2 nested fixture. Tree = nested lists; leaf ints are nodes."""
from itertools import combinations
from math import log2


def plogp(x):
    return x * log2(x) if x > 0 else 0.0


def build(n, a, b, c):
    # 4 subgroups of K_n: g0,g1 in top A; g2,g3 in top B
    groups = [list(range(i * n, (i + 1) * n)) for i in range(4)]
    w = {}
    for g in groups:
        for u, v in combinations(g, 2):
            w[(u, v)] = w.get((u, v), 0) + a
    # one bridge edge between subgroups in same top group
    w[(groups[0][0], groups[1][0])] = b
    w[(groups[2][0], groups[3][0])] = b
    # one bridge between top groups
    w[(groups[1][1], groups[2][1])] = c
    return 4 * n, w, groups


def members(t):
    return [t] if isinstance(t, int) else [m for s in t for m in members(s)]


def codelength(N, w, tree):
    k = [0.0] * N
    for (u, v), x in w.items():
        k[u] += x
        k[v] += x
    K = sum(k)
    p = [x / K for x in k]

    def exit_rate(ms):
        s = set(ms)
        return sum(x for (u, v), x in w.items() if (u in s) != (v in s)) / K

    def cb(rates):
        tot = sum(rates)
        if tot == 0:
            return 0.0
        return -sum(plogp(r / tot) for r in rates) * tot

    def rec(t, is_root):
        # codebook of module t: its exit (unless root) + children entries/visits
        rates = [] if is_root else [exit_rate(members(t))]
        L = 0.0
        for ch in t:
            if isinstance(ch, int):
                rates.append(p[ch])
            else:
                rates.append(exit_rate(members(ch)))
                L += rec(ch, False)
        return L + cb(rates)

    return rec(tree, True)


for n in (3, 4, 5):
    for (a, b, c) in [(1, 1, 1), (2, 1, 1), (3, 1, 1), (4, 1, 1), (5, 2, 1), (8, 2, 1), (10, 3, 1)]:
        N, w, g = build(n, a, b, c)
        three = [[g[0], g[1]], [g[2], g[3]]]
        four = [g[0], g[1], g[2], g[3]]
        two = [g[0] + g[1], g[2] + g[3]]
        one = [list(range(N))]
        flat = list(range(N))
        L3, L4, L2, L1 = (codelength(N, w, t) for t in (three, four, two, one))
        best2 = min(L4, L2, codelength(N, w, flat))
        print(f"n={n} a={a} b={b} c={c}  3lvl={L3:.6f}  2lvl-4mod={L4:.6f}  2lvl-2mod={L2:.6f}  "
              f"flat={codelength(N, w, flat):.6f}  3lvl<best2={L3 < best2}  argmin2={'4mod' if L4 < L2 else '2mod'}")
