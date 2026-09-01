# CD reference arm — invocation route and codelength comparability

Node CD-16. Evidence gathered and executed 2026-09-01 on macOS 26.5.2 (Darwin 25.5.0) arm64,
Python 3.14.7. Every number below was produced by a command run that day; nothing is recalled.

Scope: the INVOCATION ROUTE and the COMPARABILITY OF THE PRINTED NUMBER. CD-1 already fixed the
reference identity and it is not reopened here. This memo touches no Rust and adds no dependency.

Working directory for all downloads, builds and runs, entirely outside the workspace:
`/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla/fcf05181-429b-441a-bb91-2ac868aa1179/scratchpad/cd16/`

---

## 1. The artifact actually obtained

Two admissible artifacts were obtained, both at v2.15.1. Both are the SAME C++ codebase — proven in
§6, not assumed.

### Arm P — PyPI wheel (prebuilt)

| field | value | how established |
|---|---|---|
| channel | PyPI `infomap` | `GET https://pypi.org/pypi/infomap/json`, accessed 2026-09-01 |
| file | `infomap-2.15.1-cp314-cp314-macosx_15_0_arm64.whl` | `pip download infomap==2.15.1 --only-binary=:all:` |
| sha256 | `efebbcae09aec4b1dba5b51fbefd0f05e98c5428b2cddf06e6cdcd4aa0129b11` | `shasum -a 256` of the downloaded file; byte-equal to the PyPI JSON `digests.sha256` for that filename |
| upload time | `2026-08-04T09:04:10.841397Z` (cp314 macOS wheel), `2026-08-04T09:04:20.679918Z` (sdist) | PyPI JSON `upload_time_iso_8601` |
| yanked | `False` | PyPI JSON `yanked`, release-level and file-level |
| licence | `GPL-3.0-or-later` | PyPI JSON `info.license_expression`; installed `METADATA` lines `License-Expression: GPL-3.0-or-later` and `License-File: LICENSE_GPLv3.txt` |
| advisories | ZERO | `POST https://api.osv.dev/v1/query {"package":{"name":"infomap","ecosystem":"PyPI"},"version":"2.15.1"}` -> `{}`. **Positive control**: the same query for `requests` 2.19.0 returned `GHSA-9hjg-9r4m-mvj7`, so the empty result is a real zero and not a broken query. |

**VERSION AS REPORTED BY THE RUNNING TOOL** (not from a web page):

```
$ ./venv/bin/infomap --version
Infomap version 2.15.1 compiled with OpenMP
See www.mapequation.org for terms of use.
```

That banner is emitted by the C++ layer, not by Python metadata:
`src/io/ProgramInterface.cpp:321-327`

```cpp
void ProgramInterface::exitWithVersionInformation() const
{
  Log() << m_programName << " version " << m_programVersion;
#ifdef _OPENMP
  Log() << " compiled with OpenMP";
#endif
```

`m_programVersion` is constructor-injected (`ProgramInterface.cpp:243`) from `Config.cpp:408`, which
passes `INFOMAP_VERSION`, defined at `src/version.h:15`:

```cpp
const char* const INFOMAP_VERSION = "2.15.1"; // x-release-please-version
```

The wheel ships the compiled core as `infomap/_infomap.cpython-314-darwin.so` plus a bundled
`infomap/.dylibs/libomp.dylib`, and carries `infomap-2.15.1.dist-info/licenses/LICENSE_GPLv3.txt`.

### Arm S — source build from the GitHub tag

| field | value | how established |
|---|---|---|
| source | `https://github.com/mapequation/infomap/archive/refs/tags/v2.15.1.tar.gz` | `curl -sSL` |
| tag commit | `0de17d0664c9c4ba2ae603e231a9e6a1e013af23` | `GET https://api.github.com/repos/mapequation/infomap/git/ref/tags/v2.15.1` -> `"object": {"sha": "0de17d0664c9c4ba2ae603e231a9e6a1e013af23", "type": "commit"}` |
| release published | `2026-08-04T08:31:30Z` | `GET .../releases/tags/v2.15.1` -> `"published_at": "2026-08-04T08:31:30Z"` |
| licence | `GPL-3.0` | `GET https://api.github.com/repos/mapequation/infomap/license` -> `"spdx_id": "GPL-3.0"`, file `LICENSE_GPLv3.txt` |
| downloaded tarball sha256 | `6988eaffab6b8416a5fd7bfa4d6d6bb517ca153f335a04ff2f669d3a71fb7925` | `shasum -a 256` |
| built binary sha256 | `04e5f4cf5930fcb1724a01a3e0d6b74b3c85ecd25a122555a257b574c8c9bfb4`, 1.8 MiB, mode 755 | `shasum -a 256 Infomap` after `make build-native -j8` |

```
$ ./ex_gh/infomap-2.15.1/Infomap --version
Infomap version 2.15.1 compiled with OpenMP
See www.mapequation.org for terms of use.
```

**CAVEAT on the GitHub tarball sha256.** GitHub does not guarantee byte-stability of
auto-generated archive tarballs. The stable identity for arm S is the tag commit sha
`0de17d0664c9c4ba2ae603e231a9e6a1e013af23`; treat `6988eaff…` as a record of what THIS session
fetched, not as a pin. The PyPI sdist sha256
`fc5e702130609a08bc903707f0fca3b8f585ba4b16ef730ee93c7bb9e2d80c66` and the wheel sha256 above ARE
registry-authoritative and immutable.

**Note on licence-string skew, both PRIMARY and both correct.** PyPI records
`GPL-3.0-or-later`; the GitHub licence API records `GPL-3.0`. They disagree because they are
different classifiers over the same `LICENSE_GPLv3.txt`. Neither is a copyleft-free reading, so
nothing downstream turns on it.

---

## 2. Worked round trip on a hand-checkable graph

### Input bytes

`two_triangles.net`, sha256 `cab75e0f858edf8ea68c543a5fbe6ecff4ccf1181aa7539a4ed49938ec3ba385`,
Pajek format, two triangles joined by one bridge:

```
*Vertices 6
1 "a"
2 "b"
3 "c"
4 "d"
5 "e"
6 "f"
*Edges
1 2 1
1 3 1
2 3 1
3 4 1
4 5 1
4 6 1
5 6 1
```

### Exact argv

```
./venv/bin/infomap two_triangles.net out1 --two-level --flow-model undirected --markov-time 1 --seed 123 --num-trials 10 --clu --tree
```

Positional form is `Infomap <network_file> <out_directory> [options]` — the tool prints exactly that
usage line on an unrecognised option.

### Exact stdout (abridged only by deleting the eight identical repeated trial blocks 2-9)

```
Infomap v2.15.1
   started 2026-09-01 00:07:37
- Input      two_triangles.net
- Output     out1/
- Options    tree, clu, two-level, flow-model = undirected, markov-time = 1, seed = 123, num-trials = 10

- Runtime    OpenMP 202011 with 12 threads

Network
  Input                         two_triangles.net
  Direction                     undirected
  Type                          first-order
  Nodes                         6
  Links                         7
  Total weight                  7

Flow
  Model                         undirected
  Method                        undirected links
  Node flow sum                 1
  Link flow sum                 1

Trial 1/10 started 2026-09-01 00:07:37

Optimization
  - Two-level     9.23%, 0% -> codelength 2.320730357, 2 modules

Done trial 1/10 in 8.5583e-05s | codelength 2.320730357
  - Output        2 files -> out1/two_triangles.{tree,clu}

  ... trials 2-9 identical, each "codelength 2.320730357, 2 modules" ...

Done trial 10/10 in 3.2709e-05s | codelength 2.320730357

Summary after 10 trials
  Trial  Codelength     Top modules  Best
      1   2.320730357            2  best
     ...
     10   2.320730357            2  tie
  Codelength min/avg/max        2.320730357 / 2.320730357 / 2.320730357
  Top modules min/avg/max       2 / 2.0 / 2
  Nodes                         6
  Links                         7
  Average degree                2.3
  Top modules                   2 (2 non-trivial)
  Levels                        2
  One-level codelength          2.556656707
  Best codelength               2.320730357
  Relative savings              9.23%


Levels
  Level  Modules  Leaves  Avg children  Module bits  Leaf bits  Total bits
      1        2       0          2.00     0.142857   0.000000    0.142857
      2        0       6          3.00     0.000000   2.177873    2.177873
  Total        2       6          2.75     0.142857   2.177873    2.320730


Finished 2026-09-01 00:07:37 in 0.00362917s
```

### Exact output file contents

`out1/two_triangles.tree` (491 B):

```
# v2.15.1
# ./Infomap two_triangles.net out1 --two-level --flow-model undirected --markov-time 1 --seed 123 --num-trials 10 --clu --tree
# started at 2026-09-01 00:07:37
# completed in 0.00362917 s
# trials 10 of 10
# partitioned into 2 levels with 2 top modules
# codelength 2.32073 bits
# relative codelength savings 9.22792%
# flow model undirected
# path flow name node_id
1:1 0.142857 "a" 1
1:2 0.142857 "b" 2
1:3 0.214286 "c" 3
2:1 0.214286 "d" 4
2:2 0.142857 "e" 5
2:3 0.142857 "f" 6
```

`out1/two_triangles.clu` (469 B):

```
# v2.15.1
# ./Infomap two_triangles.net out1 --two-level --flow-model undirected --markov-time 1 --seed 123 --num-trials 10 --clu --tree
# started at 2026-09-01 00:07:37
# completed in 0.00362917 s
# trials 10 of 10
# partitioned into 2 levels with 2 top modules
# codelength 2.32073 bits
# relative codelength savings 9.22792%
# flow model undirected
# module level 1
# node_id module flow
1 1 0.142857
2 1 0.142857
3 1 0.214286
4 2 0.214286
5 2 0.142857
6 2 0.142857
```

No `_states` file was produced. `_states` is a suffix applied only to state/higher-order networks
(`src/io/OutputFormats.cpp:58,62,66,85` register `clu_states`/`tree_states`/… with suffix
`"_states"`); a first-order input never emits one.

### Partition parsed back out

From `.clu` column 2, and identically from the `.tree` path prefix before `:` —

- module 1 = {1 "a", 2 "b", 3 "c"}
- module 2 = {4 "d", 5 "e", 6 "f"}

which is the intended two-triangle partition. The node-flow column equals degree/(2m): degree-2
nodes `2/14 = 0.142857`, degree-3 nodes `3/14 = 0.214286`.

### Machine-readable route (RECOMMENDED for CD-13)

The `--tree`/`--clu` headers round the codelength to six significant figures (`2.32073`), which is
NOT enough precision for an A/B gate. `-o json` emits the full double. Adding `-o json` to the same
argv produced `outjson/two_triangles.json`:

```json
{"version":"v2.15.1","args":"two_triangles.net outjson --two-level --flow-model undirected --markov-time 1 --seed 123 --num-trials 10 -o json","startedAt":"2026-09-01 00:12:53","completedIn":0.001983291,"codelength":2.3207303568337894,"numLevels":2,"numTopModules":2,"numModules":[2,0],"relativeCodelengthSavings":0.09227924497660156,"directed":false,"flowModel":"undirected","higherOrder":false,"nodes":[{"path":[1,1],"modules":[1],"name":"a","flow":0.142857,"mec":0.173367,"id":1},{"path":[1,2],"modules":[1],"name":"b","flow":0.142857,"mec":0.173367,"id":2},{"path":[1,3],"modules":[1],"name":"c","flow":0.214286,"mec":0.230673,"id":3},{"path":[2,1],"modules":[2],"name":"d","flow":0.214286,"mec":0.230673,"id":4},{"path":[2,2],"modules":[2],"name":"e","flow":0.142857,"mec":0.173367,"id":5},{"path":[2,3],"modules":[2],"name":"f","flow":0.142857,"mec":0.173367,"id":6}],"modules":[{"path":[0],"enterFlow":0.0,"exitFlow":0.0,"numEdges":1,"numChildren":2,"codelength":0.142857},{"path":[1],"enterFlow":0.0714286,"exitFlow":0.0714286,"numEdges":3,"numChildren":3,"codelength":0.0},{"path":[2],"enterFlow":0.0714286,"exitFlow":0.0714286,"numEdges":3,"numChildren":3,"codelength":0.0}]}
```

`--json` is NOT a flag — it is rejected with `Error: Unrecognized option: '--json'`. The selector is
`-o` / `--output`, `src/io/ParameterCatalog.cpp:461-470`:

> "Write selected output formats as a comma-separated list without spaces, e.g. -o clu,tree,ftree.
> Options: clu, tree, ftree, newick, json, csv, network, states, flow."

The per-module `exitFlow` of `0.0714286` in that JSON is `1/14`, matching the hand computation in
§3 exactly.

---

## 3. Is the printed codelength comparable to an independently computed two-level codelength?

**YES — but only under `--two-level` and only at `--markov-time 1`. Under the DEFAULT invocation it
is NOT, and under `--markov-time != 1` it is NOT.** Each half is executed below.

### Units: bits

`src/utils/infomath.h:43-46`:

```cpp
INFOMAP_HOT INFOMAP_ALWAYS_INLINE inline double plogp(double p)
{
  return INFOMAP_LIKELY(p > 0.0) ? p * log2(p) : 0.0;
}
```

Base-2, so the reported figure is in BITS. The `.tree`/`.clu` headers say so literally:
`# codelength 2.32073 bits`.

### Convention: the standard two-level map equation

`src/core/MapEquation.h:229-231`:

```cpp
indexCodelength = enterFlow_log_enterFlow - enter_log_enter - exitNetworkFlow_log_exitNetworkFlow;
moduleCodelength = -exit_log_exit + flow_log_flow - nodeFlow_log_nodeFlow;
codelength = indexCodelength + moduleCodelength;
```

That is the plogp expansion of `L(M) = q_exit * H(Q) + sum_i p_i * H(P_i)` — Rosvall & Bergstrom's
two-level map equation, with no Infomap-specific extra term.

### Executed cross-check against an independent implementation

An independent computation of `L(M)` was written from the map-equation definition alone (Python,
`math.log2`, no Infomap code) over the same graph and the same partition:

```
one_level_codelength = 2.556656707
index/module bits    = 0.142857143
leaf bits            = 2.177873214
two_level_codelength = 2.320730357
relative_savings_pct = 9.22792
```

Infomap printed `2.320730357`, one-level `2.556656707`, relative savings `9.23%` / `9.22792%`, index
bits `0.142857`, leaf bits `2.177873`. **Every digit Infomap printed matches the independent
computation.** The printed codelength is therefore a directly comparable two-level codelength on the
same graph and partition.

### WHERE IT STOPS BEING COMPARABLE — 1: the default is HIERARCHICAL, not two-level

`src/io/ParameterCatalog.cpp:524-527` declares `--two-level`:

> "Optimize a two-level partition instead of the default multi-level hierarchy."

Executed on the bundled `examples/networks/ninetriangles.net`, same seed, same flow model,
`--num-trials 10`:

| invocation | best codelength | levels | top modules |
|---|---|---|---|
| default (multi-level) | `3.38583082` | 3 | 3 |
| `--two-level` | `3.517754809` | 2 | 9 |

Same graph, same seed, DIFFERENT number and DIFFERENT partition. **A default-invocation codelength
compared against our two-level evaluator is not a measurement.** CD-13 MUST pass `--two-level`.

### WHERE IT STOPS BEING COMPARABLE — 2: markov time rescales the objective BEFORE the figure

`src/core/InfomapBase.cpp:1908-1918`:

```cpp
bool changeMarkovTime = std::abs(markovTime - 1) > 1e-3;
if (changeMarkovTime) {
  Console::detail(1, "rescale link flow with global Markov time {:g}", markovTime);
}

network.forEachLink([&](unsigned int sourceIndex, unsigned int targetIndex, double weight, double& flow) {
  // Ignore self-links in optimization as it doesn't change enter/exit flow on modular level
  if (sourceIndex != targetIndex) {
    m_leafNodes[sourceIndex]->addOutEdge(*m_leafNodes[targetIndex], weight, flow * markovTime);
  }
});
```

Link flow is multiplied by markov time BEFORE optimization; node visit rates are untouched.
So the reported codelength at `t != 1` is the value of the RESCALED objective, not the plain
two-level codelength of the returned partition.

Executed on `two_triangles.net`, `--two-level --flow-model undirected --seed 123`:

| `--markov-time` | best codelength | partition returned |
|---|---|---|
| `1` | `2.320730357` | {1,2,3}{4,5,6} |
| `0.5` | `2.006684566` | {1,2,3}{4,5,6} — IDENTICAL partition |
| `2` | `2.556656707` | one module (all six) |

At `t = 0.5` the partition is byte-identical to the `t = 1` partition but the printed number is
`2.006684566`, not `2.320730357`. The independent computation reproduces `2.006684566` exactly when
the exit flows — and only the exit flows — are scaled by `0.5`. `t = 2` collapses to one module,
matching the flag's own description at `src/io/ParameterCatalog.cpp:631-638`:

> "Scale link flow to change the cost of moving between modules. Higher values result in fewer
> modules."

Default `1`, min `0`.

### WHAT IS COMPARABLE — stated plainly, because CD-13 gating rests on it

1. **At `--two-level --markov-time 1`, the printed `codelength` IS directly comparable** to a
   two-level map-equation codelength computed independently on the same graph and partition. Proven
   to nine printed digits above.
2. **At any other markov time, the printed number is NOT.** What IS comparable there is the
   **PARTITION**. CD-13 should take Infomap's partition, then score it with OUR OWN evaluator, and
   score our partition with that same evaluator. **Comparing two objective values that each
   implementation computed for itself is exactly the "two numbers under different conventions"
   failure DL-254's A/B exists to avoid.**
3. The safest gate shape is therefore **one evaluator, two partitions.** Use the printed codelength
   only as a cross-check of that evaluator at `t = 1`, where it is provably the same quantity.
4. **Codelength ties do not imply partition identity.** Measured — §5.

---

## 4. How it is invoked so it cannot reach the shipped dependency graph

**Route used and recommended: an EXTERNAL PROCESS from a branch-only path.** Two concrete forms,
both executed this session:

- **Arm P**: a Python venv holding only `infomap==2.15.1`, invoked as
  `<venv>/bin/infomap <net> <outdir> …`. Nothing enters Cargo. The venv carries a bundled
  `libomp.dylib` and needs no system build toolchain.
- **Arm S**: a source tree built with `make build-native`, invoked as
  `<tree>/Infomap <net> <outdir> …`. `otool -L` on the built binary shows only
  `/opt/homebrew/opt/libomp/lib/libomp.dylib`, `/usr/lib/libc++.1.dylib`, `/usr/lib/libSystem.B.dylib`.

Neither form links into, is vendored into, or is declared by any Hylla manifest. The reference is
GPL-3.0; it is run as a separate program whose only interface is argv, files on disk, and stdout.

### The concrete file that would have to change to make it a Cargo dependency

**`/Cargo.toml` — the workspace root manifest. Two distinct sites:**

- **`Cargo.toml:3`, re-derived this session:**

  ```toml
  members = ["crates/*", "xtask"]
  ```

  **This is the specific hazard.** The membership is a GLOB. Placing a reference tree, an `-sys`
  crate, or even a scratch build directory anywhere under `crates/` makes it a workspace member
  with NO edit to any file at all. A GPL-3.0 tree could enter the workspace by `mkdir` alone. That
  is why every byte of this node's work lives outside the worktree.
- **`Cargo.toml:18`, `[workspace.dependencies]`** — the table a linked or FFI arm would have to be
  declared in, plus the consuming member's own `crates/<name>/Cargo.toml` `[dependencies]` entry.

**Both routes are FORBIDDEN.** HYLLA.md §2: "NO COPYLEFT DEPENDENCY IN THE SHIPPED BINARY". DL-254
at `docs/MVP_DECISIONS_LOG.md:9271` makes it falsifiable: *"a comparison arm appearing in the
shipped dependency graph."* The reference arm stays an external process on a branch, permanently.

**Operational guard for CD-13:** run the reference from a path outside the worktree entirely — a
scratch dir, or a venv outside the repo. If it must live in-repo on a branch, it must NOT be under
`crates/`; the glob at `Cargo.toml:3` is the whole reason.

---

## 5. Alignment method for the A/B

**The reference partitions the SAME graph we hand it, so the node ids DO correspond one to one.**
This is materially unlike the CD-2 graphify baseline, where CD-2 UNKNOWN-1 records that there is NO
id join at all. **Do not conflate the two comparisons.** Here alignment is a plain equality join on
the id column; there, no join exists.

**Executed proof that ids round-trip verbatim.** Input `sparse_ids.txt` used non-contiguous ids
100/200/300/400/500/600 plus an isolate 777. Output `.clu` body:

```
100 1 0.142857
200 1 0.142857
300 1 0.214286
400 2 0.214286
500 2 0.142857
600 2 0.142857
777 2 0
```

Infomap echoes the integer id we supplied — it does not renumber. Codelength was identical to the
1..6 run (`2.320730357`), so relabelling to arbitrary integers is flow-neutral. There is no
`--zero-based-numbering` and no `--input-format` flag in v2.15.1: a grep over `src/` found no CLI
declaration for either. **Control**: the same grep for `markov-time` over `src/` hits
`src/io/ParameterCatalog.cpp`, so the grep works and the zero is a real zero. The only matches for
"zero-based" were internal `toZeroBasedIndex` maps in `src/core/MemMapEquation.cpp`,
`src/core/RegularizedMultilayerMapEquation.cpp` and `src/utils/FlowCalculator.cpp` — physical-node
reindexing internals, not a CLI option.

### What would break the correspondence — all four, named

1. **ID TYPE.** `NodeId` is `pub struct NodeId(SmolStr)` at
   `crates/hylla-model/src/ids.rs:23` — a STRING. Infomap's `node_id` column is an unsigned integer.
   **CD-13 must construct and RETAIN an explicit bijection `NodeId <-> u32`** and join through it.
   Losing that map loses the comparison. Emitting the `NodeId` as the Pajek `"name"` field is a
   useful redundant check — the `.tree` and JSON outputs both carry `name` — but the join key is the
   integer.
2. **INDEX BASE.** Pajek `*Vertices N` requires ids `1..N`. A 0-based emitter silently shifts every
   id by one and the comparison becomes a rotation of the true one — a defect that would present as
   a poor partition rather than as a bug. Either emit 1-based Pajek, or use a link list with
   arbitrary integers as demonstrated above.
3. **ISOLATES — MEASURED HAZARD.** Node 777 has degree 0 and flow 0. Infomap did NOT give it a
   singleton module; it assigned it to module 2 arbitrarily, and the stdout summary reported
   "Top modules 2 (2 non-trivial)". A zero-flow node contributes nothing to the codelength, so its
   module label is UNCONSTRAINED by the objective. Any partition-similarity metric — NMI, ARI,
   Jaccard — computed with isolates included is measuring an arbitrary choice. **CD-13 must exclude
   zero-degree nodes from the alignment set, or assign them singletons on BOTH sides before
   scoring.**
4. **CODELENGTH TIES ARE NOT PARTITION IDENTITY — MEASURED.** In the `sparse_ids.txt` run, trial 5
   returned **3 top modules** while trials 1-4 returned **2**, and all five reported the identical
   codelength `2.320730357`; the summary table marked trial 5 `tie`. The isolate is what moved.
   **A gate comparing only codelengths will report agreement across genuinely different partitions.**
   Compare BOTH the objective value and the partition.

Orientation note. An `Edge` is directed — `crates/hylla-model/src/edge.rs:1` (*"`Edge` — a directed
graph relationship carrying full provenance"*) and `:192` (*"A directed, provenance-carrying
relationship between two nodes."*). Executed on the same Pajek `*Edges` file,
`--flow-model directed` gave best codelength `1.808241199` with node flows `1 -> 0`,
`2 -> 0.0654964`, `6 -> 0.362912`: the `*Edges` rows are read as one-way source->target links under
a directed model. **The flow model changes the GRAPH's semantics, not just the objective, so the A/B
must fix one flow model on both sides and declare it.**

---

## 6. The fork — WHICH reference arm, delivered with evidence, NOT picked

DL-254 at `docs/MVP_DECISIONS_LOG.md:9249-9254` permits a comparison arm "including a Python one"
but NAMES NONE. **Nothing about the choice below follows from DL-254.** It is delivered as a fork
for the orchestrator or developer to resolve.

### Are they the same codebase at the same version? EXECUTED — YES.

```
$ diff -rq ex_pypi/infomap-2.15.1/src ex_gh/infomap-2.15.1/src
SRC_DIFF_EXIT=0
```

88 files each side (31 `.cpp`, 57 `.h`), **byte-identical, zero differences**. Spot hash:
`src/io/ParameterCatalog.cpp` is `4d896cfae73784b509a6f1a77c744d817617bccc898c5d614ee45381d906d02c`
in BOTH trees. The only divergence anywhere is in `interfaces/`, and it is MANIFEST scope, not code:
the sdist omits `interfaces/{R,js,swig,parameters}` and `interfaces/python/source`, and adds a
generated `infomap.egg-info`. `src/` — the entire algorithm — is the same bytes.

### Do they produce the same NUMBER? EXECUTED — YES.

Same input, same argv, both arms:

| arm | best codelength | one-level | partition |
|---|---|---|---|
| P (PyPI wheel) | `2.320730357` | `2.556656707` | {1,2,3}{4,5,6} |
| S (source build) | `2.320730357` | `2.556656707` | {1,2,3}{4,5,6} |

`diff` of the two `.clu` bodies: **exit 0, byte-identical.**

### The fork

| | **Arm P — PyPI wheel `infomap==2.15.1`** | **Arm S — source build from tag v2.15.1** |
|---|---|---|
| setup | `python3 -m venv` + one `pip install` | `make build-native -j8` over 31 C++ translation units |
| host toolchain | NONE beyond Python 3.11-3.14 | C++ compiler, `make`, and on this host homebrew `libomp` AND homebrew `fmt` headers — the build's warnings came from `/opt/homebrew/include/fmt/base.h`, i.e. system fmt rather than the vendored copy |
| CMake | not needed | not needed via `make build-native`. **CD-1's CMake >= 3.21 requirement applies to the CMake path only**: `cmake` was ABSENT on this host (`which cmake` -> not found) and the build still succeeded |
| pinnable identity | wheel sha256 + sdist sha256, registry-immutable | tag commit sha `0de17d06…`; the archive tarball sha256 is NOT guaranteed stable by GitHub |
| yank / advisory surface | queryable: PyPI `yanked=False`, OSV zero with a positive control | no registry; must be re-derived from GitHub each time |
| reproducibility across machines | HIGH — same prebuilt artifact everywhere, sha-verified | LOWER — output depends on local compiler, libomp and fmt versions |
| Python API in addition to CLI | YES (`import infomap`), plus networkx / igraph / scipy IO adapters | CLI plus a static `libInfomap.a` via `make build-lib` |
| provenance transparency | prebuilt binary; source must be fetched separately to audit | the source is what you built |
| licence | GPL-3.0-or-later, external process only | GPL-3.0, external process only |
| numeric result | identical (measured above) | identical (measured above) |

**Both arms are ADMISSIBLE.** They are the same code and produce the same output bytes. The fork is
NOT about correctness; it is about reproducibility and setup cost.

Arguments, so the pick is informed rather than defaulted:

- **For P**: a sha256-pinnable artifact means an A/B rerun on another machine reproduces exactly.
  Arm S's binary is a function of the local toolchain, so a future rerun could differ for reasons
  having nothing to do with our algorithm. That is a real hazard for a gate re-run across cascade
  rounds.
- **For P**: zero build toolchain. The Hylla tree is pure Rust; arm S drags a C++ build into the
  developer loop even though it never touches the shipped binary.
- **For S**: no opaque prebuilt binary is executed. If a falsifier wants to attribute a divergence
  to a compiler flag, arm S is the only arm where the flags are visible and changeable.
- **For S**: it is the only arm that would also yield a static `libInfomap.a` if the A/B ever needed
  in-process invocation. **That is a hazard at least as much as a feature** — it is the shape that
  could tempt someone toward linking, which DL-254 forbids.
- **Neither is separated by licence**: both are GPL-3.0 and both are run as external processes.

**No recommendation is recorded here, deliberately.** A memo asserting the choice would be the
failure clause 6 exists to catch.

---

## 7. Ready-to-use invocation contract for CD-13

```
<reference-binary> <input.net> <out_dir> \
    --two-level \
    --flow-model {undirected|directed|undirdir|outdirdir|rawdir|precomputed} \
    --markov-time <t> \
    --seed <s> \
    --num-trials <n> \
    -o json
```

- `--two-level` is MANDATORY for comparability (§3).
- `-o json` for the full-precision `codelength` and per-node module assignment (§2).
- Read `codelength` and `nodes[].id` / `nodes[].modules[0]` from the JSON.
- At `t != 1`, treat `codelength` as the SCALED objective and compare partitions, not numbers (§3).
- Exclude zero-degree nodes from partition-similarity scoring (§5).
- Defaults from `src/io/ParameterCatalog.cpp`: `--markov-time` default `1`, min `0` (`:631-638`);
  `--seed` default `123`, min `1` (`:735-742`).

---

## 8. UNVERIFIED / not attempted

- **Linux and Windows behaviour.** Everything above was executed on macOS 26.5.2 arm64 only. Not
  attempted; not claimed.
- **`--flow-model` values other than `undirected` and `directed`.** `undirdir`, `outdirdir`,
  `rawdir` and `precomputed` were NOT executed. Their existence is CD-1's finding, re-confirmed here
  only as source text, not as behaviour.
- **RUSTSEC.** Not applicable — no Rust crate is involved on either arm. OSV/PyPI was queried
  instead, with a positive control.
- **Whether the wheel's `.so` was in fact compiled from that same `src/`.** The sdist's `src/` is
  byte-identical to the tag's `src/`; the wheel's C++ banner reports `2.15.1` sourced from
  `src/version.h`; and the wheel reproduced the source build's output byte for byte on the executed
  case. That is strong convergent evidence, NOT a reproducible-build proof, and it is not claimed as
  one.
- **The `mec` field in the JSON output** (map equation centrality) was observed but not
  investigated; nothing in this memo rests on it.
