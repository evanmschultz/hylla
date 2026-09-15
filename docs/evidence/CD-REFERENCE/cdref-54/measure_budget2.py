"""CD-REFERENCE repeat budget with DISJOINT seed blocks (CLI help: trial i uses seed = base_seed + i).
Repeats r=0..4 use base seed 1 + 1000*r, --num-trials 1000. Prints JSON lines."""
import json
import sys
import time

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from measure_infomap import build, run  # noqa: E402


def main():
    for name in sys.argv[1:]:
        links, _ = build(name)
        for r in range(5):
            seed = 1 + 1000 * r
            t0 = time.time()
            _res, row = run(links, f"--flow-model undirected --silent --seed {seed} --num-trials 1000")
            row.update({"graph": name, "series": f"hier_N1000_block{r}", "wall_s": round(time.time() - t0, 1)})
            print(json.dumps(row), flush=True)


if __name__ == "__main__":
    main()
