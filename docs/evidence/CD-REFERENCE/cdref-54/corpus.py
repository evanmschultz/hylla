"""CD-REFERENCE frozen corpus generator. Emits canonical Pajek bytes to stdout; writes no files.

Usage:
  python -B corpus.py hashes            # name, nodes, edges, sha256 of canonical Pajek bytes
  python -B corpus.py emit <name>       # canonical Pajek to stdout
  python -B corpus.py truth <name>      # planted labels: node_id top_block sub_block
Requires networkx==3.6.1 (for the non-code real graphs). Cargo.lock read via `git cat-file` at a pinned commit.
"""
import hashlib
import random
import subprocess
import sys
import tomllib

REPO = "/Users/evanschultz/Developer/hylla/hylla/main"
CARGO_COMMIT = "fde3560958cbe5e52a340c18b47349855a9aca6c"
CARGO_BLOB = "e5fce845bf670eec6ddc44187dfcd81f15dd5ac3"


def code_cargo_lock():
    blob = subprocess.run(["git", "-C", REPO, "rev-parse", f"{CARGO_COMMIT}:Cargo.lock"],
                          capture_output=True, text=True, check=True).stdout.strip()
    assert blob == CARGO_BLOB, blob
    raw = subprocess.run(["git", "-C", REPO, "cat-file", "blob", CARGO_BLOB],
                         capture_output=True, check=True).stdout
    pkgs = tomllib.loads(raw.decode())["package"]
    by_name = {}
    for p in pkgs:
        by_name.setdefault(p["name"], []).append(p["version"])
    labels = sorted({f'{p["name"]} {p["version"]}' for p in pkgs})
    edges = set()
    for p in pkgs:
        src = f'{p["name"]} {p["version"]}'
        for d in p.get("dependencies", []):
            parts = d.split(" ")
            if len(parts) >= 2:
                dst = f"{parts[0]} {parts[1]}"
            else:
                vs = by_name[parts[0]]
                assert len(vs) == 1, d
                dst = f"{parts[0]} {vs[0]}"
            if dst != src:
                edges.add(tuple(sorted((src, dst))) + (1.0,))
    return labels, sorted(edges), None


def nx_graph(which):
    import networkx as nx
    assert nx.__version__ == "3.6.1", nx.__version__
    g = nx.les_miserables_graph() if which == "lesmis" else nx.karate_club_graph()
    labels = sorted(str(n) for n in g.nodes)
    edges = sorted((*sorted((str(u), str(v))), float(d.get("weight", 1.0)))
                   for u, v, d in g.edges(data=True) if u != v)
    return labels, edges, None


def planted(blocks, p_levels, seed):
    """blocks: sizes per level from top, e.g. [4,4,16] = 4 top x 4 sub x 16 nodes.
    p_levels: link probability by deepest shared level: [p_none, p_top, p_sub]."""
    rng = random.Random(seed)
    n = 1
    for b in blocks:
        n *= b
    leaf = blocks[-1]
    sub_count = blocks[1] if len(blocks) == 3 else 1
    truth = {}
    for i in range(n):
        s = i // leaf
        truth[i] = (s // sub_count, s)
    labels = [f"v{i:04d}" for i in range(n)]
    edges = []
    for i in range(n):
        for j in range(i + 1, n):
            ti, tj = truth[i], truth[j]
            shared = 0 if ti[0] != tj[0] else (1 if ti[1] != tj[1] else 2)
            if rng.random() < p_levels[shared]:
                edges.append((labels[i], labels[j], 1.0))
    return labels, edges, {labels[i]: truth[i] for i in range(n)}


CORPUS = {
    "code_cargo_lock": code_cargo_lock,
    "noncode_lesmis": lambda: nx_graph("lesmis"),
    "noncode_karate": lambda: nx_graph("karate"),
    "planted_flat": lambda: planted([8, 30], [0.01, None, 0.30], 20260914),
    "planted_nested": lambda: planted([4, 4, 16], [0.004, 0.06, 0.45], 20260915),
}


def pajek(labels, edges):
    idx = {l: i + 1 for i, l in enumerate(labels)}
    out = [f"*Vertices {len(labels)}"]
    out += [f'{idx[l]} "{l}"' for l in labels]
    out.append("*Edges")
    out += [f"{idx[u]} {idx[v]} {w:g}" for u, v, w in edges]
    return ("\n".join(out) + "\n").encode()


def main():
    cmd = sys.argv[1]
    if cmd == "hashes":
        for name, fn in CORPUS.items():
            labels, edges, _ = fn()
            deg = {l: 0 for l in labels}
            for u, v, _w in edges:
                deg[u] += 1
                deg[v] += 1
            iso = sum(1 for d in deg.values() if d == 0)
            print(name, f"nodes={len(labels)}", f"edges={len(edges)}", f"isolated={iso}",
                  f"sha256={hashlib.sha256(pajek(labels, edges)).hexdigest()}")
    elif cmd == "emit":
        labels, edges, _ = CORPUS[sys.argv[2]]()
        sys.stdout.buffer.write(pajek(labels, edges))
    elif cmd == "truth":
        labels, _e, truth = CORPUS[sys.argv[2]]()
        idx = {l: i + 1 for i, l in enumerate(labels)}
        for l in labels:
            print(idx[l], *truth[l])


if __name__ == "__main__":
    main()
