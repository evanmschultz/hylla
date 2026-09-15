"""CD-REFERENCE candidate igraph==1.0.0 community_infomap (flat membership + codelength). Prints JSON lines."""
import json
import random
import sys

sys.path.insert(0, __file__.rsplit("/", 1)[0])
import corpus  # noqa: E402
import igraph  # noqa: E402
from measure_infomap_nmi import nmi  # noqa: E402


def main():
    print(json.dumps({"igraph_version": igraph.__version__}))
    for name, fn in corpus.CORPUS.items():
        labels, edges, truth = fn()
        idx = {l: i for i, l in enumerate(labels)}
        g = igraph.Graph(n=len(labels), edges=[(idx[u], idx[v]) for u, v, _ in edges], directed=False)
        g.es["weight"] = [w for _, _, w in edges]
        random.seed(123)
        igraph.set_random_number_generator(random)
        c = g.community_infomap(edge_weights="weight", trials=100)
        row = {"graph": name, "series": "igraph_flat_trials100_pyrandom123", "codelength": c.codelength,
               "num_modules": len(c), "directed": g.is_directed()}
        if truth:
            memb = {i: m for i, m in enumerate(c.membership)}
            row["nmi_vs_planted_top"] = nmi(memb, {idx[l]: t[0] for l, t in truth.items()})
            row["nmi_vs_planted_sub"] = nmi(memb, {idx[l]: t[1] for l, t in truth.items()})
        print(json.dumps(row), flush=True)


if __name__ == "__main__":
    main()
