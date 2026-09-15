# Independent arithmetic for CD-MQ-CODELENGTH plan-QA falsification.
# Hierarchical map equation (Rosvall & Bergstrom 2011) under undirected flow,
# written from the paper's formula; tree = nested lists, leaf module = list of node ids.
from math import log2

def plogp(x):
    return x * log2(x) if x > 0 else 0.0

def setup(edges, nodes):
    s = {n: 0.0 for n in nodes}
    for a, b, w in edges:
        s[a] += w; s[b] += w
    tot = sum(s.values())
    return s, tot

def members(t):
    if isinstance(t, int):
        return {t}
    out = set()
    for c in t:
        out |= members(c)
    return out

def is_leaf(t):
    return all(isinstance(c, int) for c in t)

def exitf(edges, tot, mem):
    return sum(w for a, b, w in edges if (a in mem) != (b in mem)) / tot

def L_module(edges, s, tot, t, omit_own_exit=False, top=False):
    mem = members(t)
    qexit = 0.0 if top else exitf(edges, tot, mem)
    if is_leaf(t):
        ps = [s[n] / tot for n in t]
        rate = qexit + sum(ps)
        return plogp(rate) - plogp(qexit) - sum(plogp(p) for p in ps)
    child_q = [exitf(edges, tot, members(c)) for c in t]
    own = 0.0 if omit_own_exit else qexit
    rate = own + sum(child_q)
    idx = plogp(rate) - plogp(own) - sum(plogp(q) for q in child_q)
    return idx + sum(L_module(edges, s, tot, c, omit_own_exit) for c in t)

def L(edges, nodes, tree, **kw):
    s, tot = setup(edges, nodes)
    return L_module(edges, s, tot, tree, top=True, **kw)

def leaves(t):
    if is_leaf(t):
        return [t]
    out = []
    for c in t:
        out += leaves(c)
    return out

tri = lambda o: [(o, o+1, 1.0), (o+1, o+2, 1.0), (o, o+2, 1.0)]
print("a", L(tri(0), range(3), [[0, 1, 2]]), log2(3))
print("b", L(tri(0)+tri(3), range(6), [[0, 1, 2], [3, 4, 5]]), log2(3))

# nested graph: 4 weighted triangles, groups {T0,T1},{T2,T3}; intra-group bridge w=0.5, inter-group bridge w=0.25
E = tri(0)+tri(3)+tri(6)+tri(9)
E = [(a, b, 2.0 if a % 3 == 0 and b % 3 == 1 else w) for a, b, w in E]  # non-uniform weights
E += [(2, 3, 0.5), (8, 9, 0.5), (5, 6, 0.25)]
N = range(12)
T0, T1, T2, T3 = [0, 1, 2], [3, 4, 5], [6, 7, 8], [9, 10, 11]
flat = lambda t: L(E, N, leaves(t))
t3 = [[T0, T1], [T2, T3]]
print("d nondegenerate hier", L(E, N, t3), "flat", flat(t3))
t3deg = [[T0, T1, T2, T3]]  # root -> single intermediate -> 4 leaves
print("d DEGENERATE root->one child: hier", L(E, N, t3deg), "flat", flat(t3deg), "diff", L(E, N, t3deg) - flat(t3deg))

# top-level groups disconnected: omit intermediate module's own exit codeword
E2 = [e for e in E if e != (5, 6, 0.25)]
print("d disconnected-top: hier", L(E2, N, t3), "omit-own-exit bug", L(E2, N, t3, omit_own_exit=True))
print("d connected-top:    hier", L(E, N, t3), "omit-own-exit bug", L(E, N, t3, omit_own_exit=True))

# (e) contradiction: omit index codebook term -> does (e) move?
def L_noidx(edges, nodes, tree):
    s, tot = setup(edges, nodes)
    return sum(L_module(edges, s, tot, lf) for lf in leaves(tree))
c_tree = [T0 + T1, T2 + T3]
e_tree = [T0 + T1, T2 + T3, [12]]
print("c", L(E, N, c_tree), "c no-index", L_noidx(E, N, c_tree))
print("e", L(E, range(13), e_tree), "e no-index", L_noidx(E, range(13), e_tree))

# degree-vs-strength bug invisible under uniform weights (all 2.0)
U = [(a, b, 2.0) for a, b, _ in tri(0)+tri(3)] + [(2, 3, 2.0)]
def L_degree(edges, nodes, tree):
    return L([(a, b, 1.0) for a, b, _ in edges], nodes, tree)
print("uniform-weight c: strength", L(U, range(6), [T0, T1]), "degree-bug", L_degree(U, range(6), [T0, T1]))

# float non-associativity: order of accumulation changes bits
xs = [0.1, 0.2, 0.3, 1e-16, 0.7]
print("fwd", sum(xs).hex(), "rev", sum(reversed(xs)).hex())
