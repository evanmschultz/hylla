"""CD-REFERENCE measurement, reference arm infomap==2.15.1 via Python API (same C++ core as the CLI).
Prints JSON lines to stdout; writes no files. Run: python -B measure_infomap.py [graph ...]"""
import json
import math
import sys
from collections import Counter

sys.path.insert(0, __file__.rsplit("/", 1)[0])
import corpus  # noqa: E402
import infomap  # noqa: E402


def nmi(a, b):
    keys = sorted(a)
    n = len(keys)
    ca, cb = Counter(a[k] for k in keys), Counter(b[k] for k in keys)
    cab = Counter((a[k], b[k]) for k in keys)
    h = lambda c: -sum(v / n * math.log(v / n) for v in c.values())
    mi = sum(v / n * math.log((v / n) / ((ca[x] / n) * (cb[y] / n))) for (x, y), v in cab.items())
    ha, hb = h(ca), h(cb)
    return 1.0 if ha == 0 and hb == 0 else (0.0 if ha == 0 or hb == 0 else 2 * mi / (ha + hb))


def build(name):
    labels, edges, truth = corpus.CORPUS[name]()
    idx = {l: i + 1 for i, l in enumerate(labels)}
    return [(idx[u], idx[v], w) for u, v, w in edges], ({idx[l]: t for l, t in truth.items()} if truth else None)


def run(links, args):
    im = infomap.Infomap(args)
    for u, v, w in links:
        im.add_link(u, v, w)
    r = im.run()
    row = {"args": args, "codelength": r.codelength, "one_level_codelength": r.one_level_codelength,
           "num_top_modules": r.num_top_modules, "num_levels": r.num_levels}
    return r, row


def score(r, truth, row):
    if truth is None:
        return
    top = r.modules(depth=1)
    row["nmi_top_vs_planted_top"] = nmi(top, {k: t[0] for k, t in truth.items()})
    leaf_depth = max(1, r.num_levels - 1)
    leaf = r.modules(depth=leaf_depth)
    row["leaf_depth"] = leaf_depth
    row["nmi_leaf_vs_planted_sub"] = nmi(leaf, {k: t[1] for k, t in truth.items()})


def main():
    print(json.dumps({"infomap_version": infomap.__version__}))
    names = sys.argv[1:] or list(corpus.CORPUS)
    for name in names:
        links, truth = build(name)
        base = "--flow-model undirected --silent"
        dist = []
        for seed in range(1, 21):
            r, row = run(links, f"{base} --seed {seed} --num-trials 1")
            dist.append(row["codelength"])
        print(json.dumps({"graph": name, "series": "hier_N1_seeds1-20", "codelengths": dist,
                          "min": min(dist), "max": max(dist)}))
        for label, args in [("hier_N10_seed123", f"{base} --seed 123 --num-trials 10"),
                            ("hier_N100_seed123", f"{base} --seed 123 --num-trials 100"),
                            ("hier_N100_seed7", f"{base} --seed 7 --num-trials 100"),
                            ("twolevel_N100_seed123", f"{base} --two-level --seed 123 --num-trials 100")]:
            r, row = run(links, args)
            score(r, truth, row)
            row.update({"graph": name, "series": label})
            print(json.dumps(row), flush=True)


if __name__ == "__main__":
    main()
