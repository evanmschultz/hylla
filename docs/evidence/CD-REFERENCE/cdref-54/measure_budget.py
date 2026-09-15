"""CD-REFERENCE repeat-budget convergence for infomap==2.15.1 hierarchical undirected. Prints JSON lines."""
import json
import sys

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from measure_infomap import build, run  # noqa: E402


def main():
    for name in sys.argv[1:]:
        links, _ = build(name)
        rows = []
        for seed in range(1, 11):
            _r, row = run(links, f"--flow-model undirected --silent --seed {seed} --num-trials 100")
            rows.append((seed, row["codelength"], row["num_top_modules"], row["num_levels"]))
        best = min(rows, key=lambda x: x[1])
        prefix = [min(c for _s, c, _t, _l in rows[:k]) for k in range(1, 11)]
        print(json.dumps({"graph": name, "series": "hier_N100_seeds1-10", "rows": rows,
                          "best": best, "prefix_min_by_seed_count": prefix}), flush=True)


if __name__ == "__main__":
    main()
