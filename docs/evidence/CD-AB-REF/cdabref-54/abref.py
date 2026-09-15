"""CD-AB-REF: execute the CD-REFERENCE frozen reference (infomap==2.15.1, hierarchical, undirected,
5 x --num-trials 1000 at base seeds 1,1001,2001,3001,4001; score = min codelength) on all 5 frozen graphs.
Reuses the frozen generator + run() from cdref-54 unchanged. Writes no files; JSON lines to stdout."""
import hashlib
import json
import sys
import time
from collections import Counter

CDREF = "/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/cdref-54"
sys.path.insert(0, CDREF)
import corpus  # noqa: E402
import infomap  # noqa: E402
from measure_infomap import build, run  # noqa: E402

FROZEN_SHA = {
    "code_cargo_lock": "d60eef237b4b39f5e035becb18c32b8559902f8b7bedbee78a86e9e423b252a4",
    "noncode_lesmis": "0e1d6c012f0b10c384999707773bd45efe70d97cacbd156f6c4083d87ddea692",
    "noncode_karate": "edb4c254856578b236a397e34697d029c44b99cce1b26f581a1f955dcd5525bb",
    "planted_flat": "b50e41d4fe58a019b81f1e26b569e9ec39962c4e2567ef926211a0af7d5c0abb",
    "planted_nested": "d5f087b10bc94cd3fa3dec79ec00ac9aed350840aeafac4accfab2c5678d8738",
}
SEEDS = [1, 1001, 2001, 3001, 4001]


def c2(x):
    return x * (x - 1) / 2


def ari(a, b):
    """Adjusted Rand index, Hubert & Arabie 1985, contingency-table form. a, b: dict node -> label."""
    keys = sorted(a)
    assert sorted(b) == keys, "label sets differ"
    n = len(keys)
    nij = Counter((a[k], b[k]) for k in keys)
    ai = Counter(a[k] for k in keys)
    bj = Counter(b[k] for k in keys)
    index = sum(c2(v) for v in nij.values())
    sa = sum(c2(v) for v in ai.values())
    sb = sum(c2(v) for v in bj.values())
    expected = sa * sb / c2(n)
    maximum = (sa + sb) / 2
    if maximum == expected:
        return 1.0
    return (index - expected) / (maximum - expected)


def parse_pajek(raw):
    lines = raw.decode().split("\n")
    e = lines.index("*Edges")
    return [(int(u), int(v), float(w)) for u, v, w in (l.split(" ") for l in lines[e + 1:] if l)]


def main():
    print(json.dumps({"infomap_version": infomap.__version__, "python": sys.version.split()[0]}), flush=True)
    names = sys.argv[1:] or list(corpus.CORPUS)
    for name in names:
        labels, edges, _t = corpus.CORPUS[name]()
        raw = corpus.pajek(labels, edges)
        sha = hashlib.sha256(raw).hexdigest()
        links, truth = build(name)
        parsed_equal = parse_pajek(raw) == links
        print(json.dumps({"graph": name, "pajek_sha256": sha, "frozen_sha256": FROZEN_SHA[name],
                          "sha_match": sha == FROZEN_SHA[name], "pajek_links_equal_api_links": parsed_equal,
                          "nodes": len(labels), "edges": len(edges)}), flush=True)
        best = None
        blocks = []
        for seed in SEEDS:
            args = f"--flow-model undirected --silent --seed {seed} --num-trials 1000"
            t0 = time.time()
            r, row = run(links, args)
            row.update({"graph": name, "base_seed": seed, "wall_s": round(time.time() - t0, 1)})
            print(json.dumps(row), flush=True)
            blocks.append(row)
            if best is None or row["codelength"] < best[1]["codelength"]:
                best = (r, row)
        r, brow = best
        summary = {"graph": name, "block_codelengths": [b["codelength"] for b in blocks],
                   "min_codelength": brow["codelength"], "best_base_seed": brow["base_seed"],
                   "one_level_codelengths": sorted({b["one_level_codelength"] for b in blocks}),
                   "best_num_top_modules": brow["num_top_modules"], "best_num_levels": brow["num_levels"]}
        if truth is not None:
            depths = {}
            for d in range(1, brow["num_levels"]):
                depths[d] = len(set(dict(r.modules(depth=d)).values()))
            finest = brow["num_levels"] - 1
            top = dict(r.modules(depth=1))
            fine = dict(r.modules(depth=finest))
            t_top = {k: t[0] for k, t in truth.items()}
            t_fine = {k: t[1] for k, t in truth.items()}
            summary.update({"module_count_by_depth": depths, "finest_depth": finest,
                            "planted_top_blocks": len(set(t_top.values())),
                            "planted_finest_blocks": len(set(t_fine.values())),
                            "ari_top_vs_planted_top": ari(top, t_top),
                            "ari_finest_vs_planted_finest": ari(fine, t_fine),
                            "ctrl_pos_ari_truth_top_vs_itself": ari(t_top, t_top),
                            "ctrl_pos_ari_truth_finest_vs_itself": ari(t_fine, t_fine),
                            "ctrl_neg_ari_one_module_vs_truth_top": ari({k: 0 for k in t_top}, t_top),
                            "ctrl_neg_ari_one_module_vs_truth_finest": ari({k: 0 for k in t_fine}, t_fine)})
        print(json.dumps({"SUMMARY": summary}), flush=True)


if __name__ == "__main__":
    main()
