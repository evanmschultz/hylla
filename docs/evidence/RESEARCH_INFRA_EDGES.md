# RESEARCH — deterministically resolvable cross-file relationships in semi-structured infra/config files

Access date for every source below: **2026-09-12**. No design recommendation is given.
PRIMARY = the spec author / project itself. SECONDARY = anyone else. Every source cited here is PRIMARY.

---

## 1. Dockerfile

**Source (PRIMARY):** BuildKit Dockerfile reference, `frontend/dockerfile/docs/reference.md`, `moby/buildkit@master` —
<https://raw.githubusercontent.com/moby/buildkit/master/frontend/dockerfile/docs/reference.md>
(this file is the upstream source of <https://docs.docker.com/reference/dockerfile/>). Retrieved 2026-09-12.

### 1.1 `FROM` — base image and stage naming — VERIFIED

> "The `FROM` instruction initializes a new build stage and sets the
> [base image](https://docs.docker.com/glossary/#base-image) for subsequent
> instructions. As such, a valid Dockerfile must start with a `FROM` instruction.
> The image can be any valid image." (lines 613-616)

> "- `FROM` can appear multiple times within a single Dockerfile to
>   create multiple images or use one build stage as a dependency for another." (620-621)

> "- Optionally a name can be given to a new build stage by adding `AS name` to the
>   `FROM` instruction. The name can be used in subsequent `FROM <name>`,
>   [`COPY --from=<name>`](#copy---from),
>   and [`RUN --mount=type=bind,from=<name>`](#run---mounttypebind) instructions
>   to refer to the image built in this stage." (625-629)

> "- The `tag` or `digest` values are optional. If you omit either of them, the
>   builder assumes a `latest` tag by default." (644-646)

Syntax forms given verbatim (597-611): `FROM [--platform=<platform>] <image> [AS <name>]`,
`FROM [--platform=<platform>] <image>[:<tag>] [AS <name>]`,
`FROM [--platform=<platform>] <image>[@<digest>] [AS <name>]`.

**Resolution target:** a `FROM <name>` where `<name>` matches an earlier `AS <name>` is an
**intra-file** edge (stage→stage). Otherwise `FROM` names an **external registry image**
(`<image>[:<tag>|@<digest>]`). Note the spec's own example at 634-643 uses `COPY --from=build`
where **no stage named `build` exists in that snippet** — i.e. a resolver must handle the
unresolved-name case, which BuildKit then treats as an image reference (see 1.3).

### 1.2 `ARG` before `FROM` — interpolation into the base image reference — VERIFIED

> "`FROM` instructions support variables that are declared by any `ARG`
> instructions that occur before the first `FROM`." (658-659)

> "An `ARG` declared before a `FROM` is outside of a build stage, so it
> can't be used in any instruction after a `FROM`." (670-671)

Example given verbatim (661-667): `ARG CODE_VERSION=latest` / `FROM base:${CODE_VERSION}`.

**Environment replacement** (361-371):
> "Environment variables are notated in the Dockerfile either with
> `$variable_name` or `${variable_name}`. They are treated equivalently and the
> brace syntax is typically used to address issues with variable names with no
> whitespace, like `${foo}_bar`."

Bash-style modifiers are enumerated verbatim at 376-385: `${variable:-word}`, `${variable-word}`,
`${variable:+word}`, `${variable+word}`. Lines 387-389 state that `${variable#pattern}` /
`${variable##pattern}` are supported **only** "in a pre-release version of Dockerfile syntax, when
using the `# syntax=docker/dockerfile-upstream:master` syntax directive".

**Determinism boundary (stated, not inferred):** interpolation is deterministic **only when every
referenced `ARG` has a default in the file**. An `ARG` with no default is supplied at build
invocation (`--build-arg`), which is not in the file. The reference does not claim otherwise.

### 1.3 `COPY --from` — VERIFIED

> "By default, the `COPY` instruction copies files from the build context. The
> `COPY --from` flag lets you copy files from an image, a build stage,
> or a named context instead." (1827-1829)

> "`COPY [--from=<image|stage|context>] <src> ... <dest>`" (1832)

> "To copy from a build stage in a
> [multi-stage build](https://docs.docker.com/build/building/multi-stage/),
> specify the name of the stage you want to copy from. You specify stage names
> using the `AS` keyword with the `FROM` instruction." (1835-1838)

> "You can also copy files directly from named contexts (specified with
> `--build-context <name>=<source>`) or images." (1851-1852) — example given:
> `COPY --from=nginx:latest /etc/nginx/nginx.conf /nginx.conf` (1856)

> "The source path of `COPY --from` is always resolved from filesystem root of the
> image or stage that you specify." (1859-1860)

**Resolution target:** `--from=<name>` matching an `AS <name>` ⇒ **intra-file stage edge**;
otherwise it is an **external image** OR a **named build context** supplied on the command line
(`--build-context`), which is **not in the file**. The three-way ambiguity is resolvable to
"stage" deterministically; distinguishing "image" from "named context" is NOT decidable from the
Dockerfile alone.

### 1.4 `COPY` / `ADD` source paths — VERIFIED

`COPY` (1697-1699):
> "The `COPY` instruction copies new files or directories from `<src>` and adds
> them to the filesystem of the image at the path `<dest>`. Files and directories
> can be copied from the build context, build stage, named context, or an image."

`ADD` (1375-1377):
> "The `ADD` instruction copies new files or directories from `<src>` and adds
> them to the filesystem of the image at the path `<dest>`. Files and directories
> can be copied from the build context, a remote URL, or a Git repository."

`ADD` source dispatch (1404-1413), verbatim:
> "BuildKit detects the type of `<src>` and processes it accordingly.
> - If `<src>` is a local file or directory, the contents of the directory are copied to the specified destination.
> - If `<src>` is a local tar archive, it is decompressed and extracted to the specified destination.
> - If `<src>` is a URL, the contents of the URL are downloaded and placed at the specified destination.
> - If `<src>` is a Git repository, the repository is cloned to the specified destination."

The classification rule is **stated as syntactic** (1417-1421):
> "Any relative or local path that doesn't begin with a `http://`, `https://`, or
> `git@` protocol prefix is considered a local file path. The local file path is
> relative to the build context. For example, if the build context is the current
> directory, `ADD file.txt /` adds the file at `./file.txt` to the root of the
> filesystem in the build container."

**Resolution target:** local `<src>` resolves to a path **relative to the build context**, not to
the Dockerfile's own directory. The build context is a build-invocation argument; the Dockerfile
does not name it. Wildcards are explicitly supported ("either directly or using a wildcard",
1715-1716), so a `<src>` may be a glob rather than a single path.

### 1.5 Summary table for Dockerfile (derived strictly from the quotes above)

| Reference | Resolves to | In-repo? |
|---|---|---|
| `FROM x` where `x` matches an earlier `AS x` | build stage in same file | intra-file |
| `FROM image[:tag\|@digest]` | external registry image | external |
| `COPY --from=x`, x matches an `AS x` | build stage in same file | intra-file |
| `COPY --from=image` / named context | external image, or CLI-supplied context | external / not-in-file |
| `COPY`/`ADD` local `<src>` (no `http(s)://`/`git@` prefix) | path relative to **build context** | repo path, modulo context root + globs |
| `ADD` `http(s)://…` | remote URL | external |
| `ADD git@…` | git repository | external |
| `${VAR}` in any of the above | `ARG`/`ENV` value | deterministic only if a default is in the file |

---

## 2. GitHub Actions workflows

**Source (PRIMARY):** `github/docs@main`, `content/actions/reference/workflows-and-actions/workflow-syntax.md`
<https://raw.githubusercontent.com/github/docs/main/content/actions/reference/workflows-and-actions/workflow-syntax.md>
plus the reusable fragments it includes (paths given per quote). Retrieved 2026-09-12.
Liquid tags such as `{% data variables.product.prodname_dotcom %}` appear in the source and are
reproduced as-is inside quotes.

### 2.1 `jobs.<job_id>.needs` — VERIFIED

Source fragment: `data/reusables/actions/jobs/section-using-jobs-in-a-workflow-needs.md`
<https://raw.githubusercontent.com/github/docs/main/data/reusables/actions/jobs/section-using-jobs-in-a-workflow-needs.md>

> "Use `jobs.<job_id>.needs` to identify any jobs that must complete successfully before this job
> will run. It can be a string or array of strings. If a job fails or is skipped, all jobs that
> need it are skipped unless the jobs use a conditional expression that causes the job to continue."

Example verbatim: `job2: needs: job1` and `job3: needs: [job1, job2]`.

**Resolution target:** a **job id key within the same workflow file**. Fully intra-file, fully
deterministic (string or list of strings, no expressions in the quoted text).

### 2.2 `jobs.<job_id>.steps[*].uses` — VERIFIED

> "Selects an action to run as part of a step in your job. An action is a reusable unit of code.
> You can use an action defined in the same repository as the workflow, a public repository, or in
> a [published Docker container image](https://hub.docker.com/)." (line 616)

The doc gives an explicit resolution table (687-691), verbatim:

| Syntax | Resolves to | Recommended for |
| ------ | ----------- | --------------- |
| `$/path/to/action` | The same repository as the running workflow or action, at the running commit | Actions in the same repository |
| `{owner}/{repo}@{ref}` | The specified repository at the specified ref | Actions in another repository |
| `./path/to/action` | A path in the runner's checked-out workspace, relative to the default working directory (`{% raw %}${{ github.workspace }}{% endraw %}`) | Edge cases only |

Additional verbatim forms: `{owner}/{repo}/{path}@{ref}` described as "A subdirectory in a public
{% data variables.product.prodname_dotcom %} repository at a specific branch, ref, or SHA." (663)

On `$/` (677, 681, 683):
> "The `$/` prefix is the self repository reference. It references an action stored in the same
> repository as the workflow or action that is currently running, and resolves to that repository
> at the running commit (the same SHA as the running workflow or action)."
> "A `$/` reference must not include an `@{ref}` suffix."
> "`$/` always resolves against the repository of the file it appears in, not the repository that
> called it."

**Resolution target:** `$/path` and `./path` ⇒ **repo directory** (which must contain an action
metadata file); `{owner}/{repo}[/path]@{ref}` ⇒ **external repository at a ref**; a `docker://`
image ⇒ external registry (the doc names "published Docker container image" as a supported source;
the `docker://` literal prefix itself is NOT quoted on this page — see UNKNOWNS).

### 2.3 `jobs.<job_id>.uses` — reusable workflow call — VERIFIED

> "The location and version of a reusable workflow file to run as a job. Use one of the following
> syntaxes:" (1484)

Fragment `data/reusables/actions/reusable-workflow-calling-syntax.md`
<https://raw.githubusercontent.com/github/docs/main/data/reusables/actions/reusable-workflow-calling-syntax.md>, verbatim:

> "* `$/.github/workflows/{filename}` for a reusable workflow in the same repository. This is the
> recommended syntax for referencing a reusable workflow in the same repository. This syntax is not
> available in {% data variables.product.prodname_ghe_server %}.
> * `{owner}/{repo}/.github/workflows/{filename}@{ref}` for reusable workflows in {% ifversion fpt %}public and private{% elsif ghec or ghes %}public, internal and private{% endif %} repositories.
> * `./.github/workflows/{filename}` for reusable workflows in the same repository."

> "When you reference a reusable workflow in the same repository using `$/` or `./` (without
> `{owner}/{repo}` and `@{ref}`), the called workflow is from the same commit as the caller workflow.
> … Ref prefixes such as `refs/heads` and `refs/tags` are not allowed. **You cannot use contexts or
> expressions in this keyword.**" (emphasis in original source is not present; text is verbatim)

That last clause is the strongest determinism statement on the page: a reusable-workflow `uses:`
value is a **literal**, so `./.github/workflows/x.yml` resolves to an exact repo file with no
interpolation risk.

Input wiring is also file-resolvable (1514):
> "A pair consisting of a string identifier for the input and the value of the input. The identifier
> must match the name of an input defined by [`on.workflow_call.inputs.<inputs_id>`](…) in the called
> workflow. The data type of the value must match the type defined by
> [`on.workflow_call.inputs.<input_id>.type`](#onworkflow_callinputsinput_idtype) in the called workflow."

### 2.4 `jobs.<job_id>.steps[*].run` — PARTIAL (no path semantics defined)

> "Runs command-line programs that do not exceed 21,000 characters using the operating system's
> shell. If you do not provide a `name`, the step name will default to the text specified in the
> `run` command." (785)

> "Each `run` keyword represents a new process and shell in the runner environment. When you provide
> multi-line commands, each line runs in the same shell." (789)

**The spec defines NO reference semantics for the contents of `run:`.** It is an opaque shell
string. Any "this step invokes `./scripts/foo.sh`" edge is a heuristic over shell text, not a
spec-defined reference. The page's own example is `run: npm install` (795) — which references a
package manager, not a repo file.

### 2.5 `jobs.<job_id>.strategy.matrix` — VERIFIED

> "Use `jobs.<job_id>.strategy.matrix` to define a matrix of different job configurations." (1177)

> "A matrix will generate a maximum of 256 jobs per workflow run. This limit applies to both
> {% data variables.product.github %}-hosted and self-hosted runners." (1179)

> "The variables that you define become properties in the `matrix` context, and you can reference
> the property in other areas of your workflow file." (1181)

> "By default, {% data variables.product.github %} will maximize the number of jobs run in parallel
> depending on runner availability. The order of the variables in the matrix determines the order in
> which the jobs are created. The first variable you define will be the first job that is created in
> your workflow run." (1183)

**Determinism:** expansion of a literal matrix is deterministic and the job-creation ORDER is
specified. A matrix built from `fromJSON(...)` of a prior job's output is not (the page does not
address that case; see UNKNOWNS).

### 2.6 Summary table for Actions

| Reference | Resolves to | In-repo? |
|---|---|---|
| `needs: [a, b]` | job ids in the same file | intra-file |
| `uses: $/path/to/action` | action dir in the same repo at the running commit | repo path |
| `uses: ./path/to/action` | path in the runner **workspace** (not necessarily this repo) | repo path by convention only |
| `uses: {owner}/{repo}[/path]@{ref}` | external repo at a ref | external |
| `uses: ./.github/workflows/x.yml` / `$/.github/workflows/x.yml` | exact workflow file in same repo; **no expressions permitted** | repo file |
| `uses: {owner}/{repo}/.github/workflows/x.yml@{ref}` | workflow file in external repo at a ref | external |
| `with:` keys on a reusable call | `on.workflow_call.inputs.<id>` in the called file | cross-file, spec-defined |
| `run: …` | nothing — opaque shell string | not spec-defined |
| `strategy.matrix` literal values | N job instances, ordered by variable order | intra-file |

---

## 3. Lockfiles

### 3.1 `package-lock.json` (npm) — VERIFIED

**Source (PRIMARY):** npm CLI docs v11, `package-lock.json`
<https://docs.npmjs.com/cli/v11/configuring-npm/package-lock-json>, source file
<https://raw.githubusercontent.com/npm/documentation/main/content/cli/v11/configuring-npm/package-lock-json.mdx>. Retrieved 2026-09-12.

> "`package-lock.json` is automatically generated for any operations where npm modifies either the
> `node_modules` tree, or `package.json`. It describes the exact tree that was generated, such that
> subsequent installs are able to generate identical trees, regardless of intermediate dependency
> updates."

`packages` section:
> "This is an object that maps package locations to an object containing the information about that
> package."
> "The root project is typically listed with a key of `""`, and all other packages are listed with
> their relative paths from the root project folder."

Field semantics, verbatim:
> "- version: The version found in `package.json`"
> "- resolved: The place where the package was actually resolved from. In the case of packages
> fetched from the registry, this will be a url to a tarball. In the case of git dependencies, this
> will be the full git url with commit sha. In the case of link dependencies, this will be the
> location of the link target. `registry.npmjs.org` is a magic value meaning "the currently
> configured registry"."
> "- integrity: A `sha512` or `sha1` [Standard Subresource Integrity](…) string for the artifact
> that was unpacked in this location."
> "- link: A flag to indicate that this is a symbolic link. If this is present, no other fields are
> specified, since the link target will also be included in the lockfile."
> "- bin, license, engines, dependencies, optionalDependencies: fields from `package.json`"

Self-sufficiency claim, verbatim:
> "As of npm v7, lockfiles include enough information to gain a complete picture of the package
> tree, reducing the need to read `package.json` files, and allowing for significant performance
> improvements."

Legacy `dependencies` section:
> "Legacy data for supporting versions of npm that use `lockfileVersion: 1`. This is a mapping of
> package names to dependency objects."
> "- requires: This is a mapping of module name to version. This is a list of everything this module
> requires, regardless of where it will be installed."
> "npm v7 ignores this section entirely if a `packages` section is present, but does keep it up to
> date in order to support switching between npm v6 and npm v7."

`lockfileVersion` values, verbatim:
> "- `1`: The lockfile version used by npm v5 and v6.
> - `2`: The lockfile version used by npm v7 and v8. Backwards compatible to v1 lockfiles.
> - `3`: The lockfile version used by npm v9 and above. Backwards compatible to npm v7."

**What it authoritatively relates:** install location (a path key, e.g. `""` for root,
`node_modules/foo`) → exact version + resolved artifact URL/integrity; and, per package descriptor,
`dependencies`/`optionalDependencies` copied from that package's `package.json`. Workspace members
appear as `link: true` entries whose target is also in the file.

### 3.2 `pnpm-lock.yaml` — VERIFIED

**Source (PRIMARY):** pnpm docs, "Reading `pnpm-lock.yaml`"
<https://raw.githubusercontent.com/pnpm/pnpm.io/main/docs/lockfile.md> (renders at <https://pnpm.io/lockfile>). Retrieved 2026-09-12.

> "`pnpm-lock.yaml` is a YAML file, but it is not always a **single** YAML document. Depending on
> what the project uses, pnpm writes either one document or two"

Document table, verbatim:
> "| The **env lockfile** (first, when present) | [Config dependencies] and the pnpm version resolved
> for the project, under `configDependencies` and `packageManagerDependencies`, with the `packages`
> and `snapshots` entries they need |
> | The **project lockfile** (last, always present) | The project's own dependency graph: `importers`
> with their `dependencies`, and the matching `packages` and `snapshots` |"

Audience, verbatim:
> "This page is for tools that read `pnpm-lock.yaml` — vulnerability scanners, SBOM generators,
> dependency graph builders, and dependency update bots."

Parsing hazard, verbatim:
> "Either way, load the file with a multi-document API. A single-document one (`load()` in js-yaml,
> `yaml.safe_load` in Python, `yaml.Unmarshal` into one value in Go) either raises an error or
> silently gives you the first document — which, in a two-document lockfile, is the env document."

> "Take each document as an inventory of its own rather than merging the documents into a single
> object first. Both use the `.` importer key, and each carries its own `packages` and `snapshots`
> maps, so merging them overwrites one side's importer and loses whichever graph it held."

Example structure quoted verbatim from the doc shows `importers: .: dependencies: react: {specifier: ^19.0.0, version: 19.0.0}`
alongside `packages:` ("every package in the project's dependency graph") and `snapshots:`.

Resolution metadata, verbatim:
> "Since v12.0.0, a `packages:` entry may carry a `revision` field beside its integrity"
> "A tool that reads integrity values should treat `revision` as ordinary metadata: `integrity` is
> still a standard Subresource Integrity value pinning the exact bytes."

**What it authoritatively relates:** `importers` key (a **workspace member directory**, `.` = root)
→ its declared dependencies as `{specifier, version}` pairs; `packages` → resolution/integrity for
each `name@version`; `snapshots` → the resolved edges. **Workspace-member → dependency is a
first-class, directory-keyed relation in this format** — more directly than in npm's path-keyed
`packages` map.

### 3.3 `Cargo.lock` — PARTIAL

**Source (PRIMARY):** The Cargo Book, "Cargo.toml vs Cargo.lock"
<https://doc.rust-lang.org/cargo/guide/cargo-toml-vs-cargo-lock.html>. Retrieved 2026-09-12.

> "`Cargo.lock` contains exact information about your dependencies. It is maintained by Cargo and
> should not be manually edited."

> "`Cargo.toml` is about describing your dependencies in a broad sense, and is written by you."

> "Cargo will take the latest commit and write that information out into your `Cargo.lock` when you
> build for the first time."

The page's own example (verbatim) shows the relation structure:
```
[[package]]
name = "hello_world"
version = "0.1.0"
dependencies = [
 "regex 1.5.0 (git+https://github.com/rust-lang/regex.git#9f9f693768c584971a4d53bc3c586c33ed3a6831)",
]

[[package]]
name = "regex"
version = "1.5.0"
source = "git+https://github.com/rust-lang/regex.git#9f9f693768c584971a4d53bc3c586c33ed3a6831"
```
> "You can see that there's a lot more information here, including the exact revision you used to build."

**Workspace:** The Cargo Book, "Workspaces"
<https://doc.rust-lang.org/cargo/reference/workspaces.html>, retrieved 2026-09-12:
> "All packages share a common [`Cargo.lock`](../guide/cargo-toml-vs-cargo-lock.html) file which
> resides in the _workspace root_."
> "A _workspace_ is a collection of one or more packages, called _workspace members_, that are
> managed together."
> "All [`path` dependencies](specifying-dependencies.html#specifying-path-dependencies) residing in
> the workspace directory automatically become members."

**Why PARTIAL:** I did not retrieve a normative field-by-field specification of the `Cargo.lock`
file format from Cargo's own documentation (see UNKNOWNS). The `[[package]]` / `name` / `version` /
`source` / `dependencies` shape above is quoted from Cargo's own example, not from a field reference.

### 3.4 "Is the dependency graph in a lockfile fully determined by the file itself?"

Per-format, strictly from the quotes above:

- **npm** — the docs assert near-sufficiency, verbatim: "As of npm v7, lockfiles include enough
  information to gain a complete picture of the package tree, reducing the need to read
  `package.json` files". Note the hedge is npm's own: "reducing the need", not eliminating it. For
  `lockfileVersion: 1` files the `packages` section is absent and only the hierarchical
  `dependencies`/`requires` form exists, which npm itself calls "strictly hierarchical" and says
  "symbolic link dependencies are somewhat challenging to represent in some cases."
- **pnpm** — the project lockfile document is described as containing "The project's own dependency
  graph", and pnpm explicitly addresses "dependency graph builders" as readers. It is
  self-contained **only if the reader loads every document with a multi-document API**; a
  single-document read of a two-document file silently yields the env document.
- **Cargo** — VERIFIED for resolution ("exact information about your dependencies", "the exact
  revision"); UNVERIFIED as a formal claim that `Cargo.lock` alone determines the full graph
  including feature resolution and which members are workspace-local. I found no Cargo statement
  either way and will not assert one.

**Cross-cutting:** none of the three formats is claimed by its own docs to encode *why* an edge
exists at the level of dev/optional/peer intent without also consulting the manifest — npm does
carry `dev`/`optional`/`devOptional` flags (quoted above), pnpm carries the `importers` specifier,
Cargo's example shows no such flag.

---

## 4. Existing open-source tooling that emits these relationships as a graph

### 4.1 Syft (Anchore) — VERIFIED: emits an explicit directed graph

**Source (PRIMARY):** `anchore/syft@main` README
<https://raw.githubusercontent.com/anchore/syft/main/README.md> and the JSON schema
<https://raw.githubusercontent.com/anchore/syft/main/schema/json/schema-latest.json>. Retrieved 2026-09-12.

README, verbatim:
> "**A CLI tool and Go library for generating a Software Bill of Materials (SBOM) from container
> images and filesystems.**"
> "- Multiple output formats (**CycloneDX**, **SPDX**, **Syft JSON**, and [more](…)) including the
> ability to [convert between SBOM formats](…)"

Schema, verbatim — the output is literally an edge list:
> `"Relationship": { "properties": { "parent": { "type": "string", "description": "Parent is the ID
> of the parent artifact in this relationship." }, "child": { "type": "string", "description":
> "Child is the ID of the child artifact in this relationship." }, "type": { "type": "string",
> "description": "Type is the relationship type (e.g., \"contains\", \"dependency-of\",
> \"ancestor-of\")." } … }, "description": "Relationship represents a directed relationship between
> two artifacts in the SBOM, such as package-contains-file or package-depends-on-package." }`

`artifactRelationships` is a **required** top-level property of the document (schema lines 899-937).

Syft parses the three lockfiles in scope — verbatim schema descriptions:
> "NpmPackageLockEntry represents a single entry within the \"packages\" section of a package-lock.json file."
> "PnpmLockEntry represents a single entry in the \"packages\" section of a pnpm-lock.yaml file."
> "RustCargoLockEntry represents a locked dependency from a Cargo.lock file with precise version and checksum information."

**Output shape:** JSON document = `artifacts[]` + `artifactRelationships[]` (parent/child/type),
plus SPDX and CycloneDX renderings. This is a package/file graph — it is NOT a Dockerfile-stage or
Actions-job graph.

### 4.2 GitHub dependency graph — PARTIAL

**Source (PRIMARY):** <https://docs.github.com/en/code-security/supply-chain-security/understanding-your-software-supply-chain/dependency-graph-supported-package-ecosystems>. Retrieved 2026-09-12 via WebFetch.

Only one sentence came back verbatim and is quoted as such:
> "The **Static transitive dependencies** column also indicates whether static analysis will add
> `direct` and `transitive` labels for dependent packages in that ecosystem."

The fetch also reported that the page lists `package-lock.json` (npm), `pnpm-lock.yaml` (pnpm) and
`Cargo.lock` (Cargo) as the recommended files per ecosystem, with `package.json` / `Cargo.toml` as
additional files. **I am labelling that PARTIAL rather than VERIFIED** because the retrieval
returned it as a restructured summary, not as a verbatim table.

### 4.3 hadolint — VERIFIED: diagnostics, not a graph

**Source (PRIMARY):** `hadolint/hadolint@master` README
<https://raw.githubusercontent.com/hadolint/hadolint/master/README.md>. Retrieved 2026-09-12.

> "A smarter Dockerfile linter that helps you build [best practice][] Docker images. The linter
> parses the Dockerfile into an AST and performs rules on top of the AST. It stands on the shoulders
> of [ShellCheck][] to lint the Bash code inside `RUN` instructions."

CLI, verbatim:
> "-f,--format ARG          The output format for the results [tty | json | checkstyle | codeclimate | gitlab_codeclimate | codacy | sonarqube | sarif | junit] (default: tty)"

**Output shape:** a list of rule violations (file, line, code, message) in one of those formats.
It builds an AST internally; the README makes **no claim** that it emits the AST or any
stage/edge structure. Licence note (badge line 3): "GPL-3 licensed".

### 4.4 actionlint — VERIFIED: diagnostics, and it *does* resolve `needs:` and reusable workflows

**Source (PRIMARY):** `rhysd/actionlint@main` README
<https://raw.githubusercontent.com/rhysd/actionlint/main/README.md> and
<https://raw.githubusercontent.com/rhysd/actionlint/main/docs/usage.md>. Retrieved 2026-09-12.

README, verbatim:
> "[actionlint][repo] is a static checker for GitHub Actions workflow files."
> "- **Actions usage check** to check that inputs at `with:` and outputs in `steps.{id}.outputs` are correct"
> "- **Reusable workflow check** to check inputs/outputs/secrets of reusable workflows and workflow calls"
> "- **[shellcheck][] and [pyflakes][] integrations** for scripts at `run:`"
> "- **Other several useful checks**; [glob syntax][filter-pattern-doc] validation, dependencies check for `needs:`, runner label validation, cron syntax validation, ..."

usage.md, verbatim:
> "`-format` option can flexibly format error messages with [Go template syntax][go-template]."
> "[The Static Analysis Results Interchange Format (SARIF)][sarif] is a standardized format for the results of static analysis tools."

**Output shape:** an error list (`file:line:col: message [rule]`), templatable to JSON or SARIF.
So actionlint *internally* resolves `needs:` edges and reusable-workflow call targets, but its
emitted artifact is diagnostics, not a graph.

### 4.5 What I did NOT find a tool for

I did not locate a primary source for any open-source tool that emits **Dockerfile stage edges** or
**Actions job/workflow edges** as a first-class graph artifact. See UNKNOWNS — this is an absence of
evidence from my searches, not an established absence.

---

## 5. Is committing lockfiles the official guidance?

### 5.1 npm — VERIFIED, unconditional, no app/library split on this page

<https://docs.npmjs.com/cli/v11/configuring-npm/package-lock-json>, retrieved 2026-09-12:
> "This file is intended to be committed into source repositories, and serves various purposes:"
> "- Describe a single representation of a dependency tree such that teammates, deployments, and
> continuous integration are guaranteed to install exactly the same dependencies."
> "- Provide a facility for users to "time-travel" to previous states of `node_modules` without
> having to commit the directory itself."
> "- Facilitate greater visibility of tree changes through readable source control diffs."

**App vs library:** this page draws the app/library-style distinction **not** for
`package-lock.json` but for shrinkwrap, verbatim:
> "The difference is that `package-lock.json` cannot be published, and it will be ignored if found
> in any place other than the root project."
> "In contrast, [npm-shrinkwrap.json](…) allows publication, and defines the dependency tree from
> the point encountered. This is not recommended unless deploying a CLI tool or otherwise using the
> publication process for producing production packages."

So: commit the lock always; a *published library's* lockfile has no effect on consumers because it
"cannot be published".

### 5.2 pnpm — VERIFIED, unconditional, no app/library split stated

<https://pnpm.io/git> (source <https://raw.githubusercontent.com/pnpm/pnpm.io/main/docs/git.md>), retrieved 2026-09-12:
> "You should always commit the lockfile (`pnpm-lock.yaml`). This is for a
> multitude of reasons, the primary of which being:
> - it enables faster installation for CI and production environments, due to
> being able to skip package resolution
> - it enforces consistent installations and resolution between development,
> testing, and production environments, meaning the packages used in testing
> and production will be exactly the same as when you developed your project"

Merge conflicts, verbatim:
> "pnpm can automatically resolve merge conflicts in `pnpm-lock.yaml`. If you have conflicts, just
> run `pnpm install` and commit the changes."
> "Be warned, however. It is advised that you review the changes prior to staging a commit, because
> we cannot guarantee that pnpm will choose the correct head - it instead builds with the most
> updated of lockfiles, which is ideal in most cases."

### 5.3 Cargo — VERIFIED, and **the bin/lib rule is NOT the current guidance**

This is the finding most likely to be misremembered. Two Cargo pages, both retrieved 2026-09-12.

The Cargo Book guide, <https://doc.rust-lang.org/cargo/guide/cargo-toml-vs-cargo-lock.html>:
> "When in doubt, check `Cargo.lock` into the version control system (e.g. Git)."

The Cargo Book FAQ, <https://doc.rust-lang.org/cargo/faq.html>, section "Why have `Cargo.lock` in
version control?":
> "While [`cargo new`](commands/cargo-new.html) defaults to tracking `Cargo.lock` in version
> control, whether you do is dependent on the needs of your package."
> "The purpose of a `Cargo.lock` lockfile is to describe the state of the world at the time of a
> successful build. Cargo uses the lockfile to provide deterministic builds at different times and
> on different systems, by ensuring that the exact same dependencies and versions are used as when
> the `Cargo.lock` file was originally generated."
> "However, this determinism can give a false sense of security because `Cargo.lock` does not affect
> the consumers of your package, only `Cargo.toml` does that."
> "*   [`cargo install`](commands/cargo-install.html) will select the latest dependencies unless
> [`--locked`](commands/cargo.html#option-cargo---locked) is passed in."
> "*   New dependencies, like those added with [`cargo add`](commands/cargo-add.html), will be locked
> to the latest version"
> "The lockfile can also be a source of merge conflicts."

**App vs library:** current Cargo text does **not** say "binaries yes, libraries no". `cargo new`
tracks it by default; the decision is framed as "dependent on the needs of your package", and the
library-specific caveat is stated as a *consequence* ("`Cargo.lock` does not affect the consumers of
your package"), not as an instruction to delete it. The guide page's plain instruction is "When in
doubt, check `Cargo.lock` into the version control system".

**Correction to any repo doc that currently says Cargo advises libraries to omit `Cargo.lock`:**
that wording should become — *Cargo's current guidance is "When in doubt, check `Cargo.lock` into
the version control system (e.g. Git)" (Cargo Book, cargo-toml-vs-cargo-lock, accessed 2026-09-12);
the FAQ notes only that the lockfile "does not affect the consumers of your package", it does not
advise libraries to omit it.*

### 5.4 Comparison

| Tool | Commit the lockfile? | App vs library distinction in the official text |
|---|---|---|
| npm | "intended to be committed into source repositories" | none for `package-lock.json`; the distinction is drawn for `npm-shrinkwrap.json` publication |
| pnpm | "You should always commit the lockfile (`pnpm-lock.yaml`)" | none stated |
| Cargo | "When in doubt, check `Cargo.lock` into the version control system"; `cargo new` tracks it by default | no bin/lib rule; "whether you do is dependent on the needs of your package" |

---

## UNKNOWNS — could not retrieve / did not verify

1. **`docker://` prefix in `uses:`** — the workflow-syntax page says an action may be "in a
   [published Docker container image]" but I did not retrieve a verbatim statement of the
   `docker://<image>` literal syntax. UNVERIFIED.
2. **Matrix built from `fromJSON()` of another job's output** — not addressed on the page I read.
   I make no claim about its determinism. UNVERIFIED.
3. **`Cargo.lock` normative field reference** — I attempted
   `raw.githubusercontent.com/rust-lang/cargo/master/src/doc/src/faq.md`,
   `.../src/doc/src/guide/cargo-toml-vs-cargo-lock.md`, `.../src/doc/src/reference/workspaces.md`
   (all HTTP 404) and `api.github.com/repos/rust-lang/cargo/contents/src/doc/src` (empty response).
   I have Cargo's rendered prose and its own example, but NOT a field-by-field spec of
   `[[package]]`, `checksum`, `source`, or the `version` header of the lock format. UNVERIFIED.
4. **Whether `Cargo.lock` alone fully determines the resolved graph** (features, workspace-member
   identification, `[patch]` effects) — no Cargo statement retrieved either way. UNVERIFIED; do not
   assert.
5. **GitHub dependency-graph supported-file table** — retrieved only as a restructured summary, not
   verbatim. The per-ecosystem file names are PARTIAL. A verbatim re-fetch of that table is owed
   before the file list is quoted anywhere.
6. **Any tool emitting Dockerfile stage graphs or Actions job graphs as an artifact** — I found
   none, but I ran no exhaustive search and the absence is UNPROVEN. Do not write "no such tool
   exists."
7. **hadolint's internal AST shape / whether it can be dumped** — not covered by the README section
   I read. UNVERIFIED.
8. **pnpm lockfile `snapshots:` field semantics** — the doc names the section ("the matching
   `packages` and `snapshots`") and its examples elide the contents with `# ...`. I did not retrieve
   a field-level definition of a `snapshots` entry. PARTIAL.
9. **`docs.docker.com/reference/dockerfile/` rendered page** — my first WebFetch of it returned
   paraphrase, so I substituted the BuildKit upstream source file, which is PRIMARY and is what that
   page is generated from. Every Dockerfile quote above is from the BuildKit file with its line
   numbers, not from the rendered page.
10. **Build-context root and `--build-arg` values** — by construction these are build-invocation
    inputs, not file contents. Stated as a limit above; no source claims otherwise, and none was
    sought.

---

## SELF-AUDIT

| # | Claim | Backing tool call this session | Verdict |
|---|---|---|---|
| 1 | FROM sets base image / starts a stage | `curl` BuildKit reference.md, Read L595-684 | VERIFIED |
| 2 | `AS name` usable in later `FROM`, `COPY --from`, `RUN --mount=…,from=` | same, L625-629 | VERIFIED |
| 3 | Omitted tag/digest ⇒ `latest` | same, L644-646 | VERIFIED |
| 4 | ARG before first FROM interpolates into FROM | same, L656-680 | VERIFIED |
| 5 | `$var` / `${var}` notation + bash modifiers; `#`/`##` only on upstream:master syntax | same, Read L361-400 | VERIFIED |
| 6 | `COPY --from=<image\|stage\|context>`; source resolved from image/stage filesystem root | same, Read L1825-1861 | VERIFIED |
| 7 | ADD src dispatch: local / tar / URL / git; non-`http(s)://`/`git@` ⇒ local, relative to build context | same, Read L1353-1421 | VERIFIED |
| 8 | COPY sources: build context, build stage, named context, image | same, Read L1676-1735 | VERIFIED |
| 9 | `needs:` = job ids in same file, string or array | `curl` github/docs needs reusable fragment | VERIFIED |
| 10 | `steps[*].uses` resolution table (`$/`, `{owner}/{repo}@{ref}`, `./`) | `curl` + Read wf-syntax.md L614-708 | VERIFIED |
| 11 | `$/` must not carry `@{ref}`; resolves against its own repo | same, L681-683 | VERIFIED |
| 12 | Reusable-workflow `uses:` three syntaxes; "You cannot use contexts or expressions in this keyword" | `curl` reusable-workflow-calling-syntax.md | VERIFIED |
| 13 | `with.<input_id>` must match `on.workflow_call.inputs.<id>` | Read wf-syntax.md L1514 | VERIFIED |
| 14 | `run:` is an opaque shell string; spec defines no file reference | Read wf-syntax.md L783-802 | VERIFIED (defined-content claim; absence-of-semantics is scoped to this page) |
| 15 | matrix: 256-job cap, variable order determines job creation order | Read wf-syntax.md L1171-1199 | VERIFIED |
| 16 | npm lock: description, `packages` keying, `resolved`/`integrity`/`link`, legacy `dependencies`/`requires`, lockfileVersion 1/2/3 | Read npm-lock.mdx (full file) | VERIFIED |
| 17 | npm: "intended to be committed into source repositories" | same, L22-32 | VERIFIED |
| 18 | npm: shrinkwrap publishable, lock not | same, L40-42 | VERIFIED |
| 19 | pnpm: one-or-two YAML documents; `importers` / `packages` / `snapshots`; multi-doc parse hazard; `revision` field | `curl` pnpm.io docs/lockfile.md (two reads) | VERIFIED |
| 20 | pnpm: "You should always commit the lockfile" + merge-conflict guidance | `curl` pnpm.io docs/git.md | VERIFIED |
| 21 | Cargo: "contains exact information about your dependencies"; "When in doubt, check `Cargo.lock` into the version control system" | WebFetch cargo guide page | VERIFIED |
| 22 | Cargo FAQ: "whether you do is dependent on the needs of your package"; "does not affect the consumers of your package" | WebFetch cargo faq.html | VERIFIED |
| 23 | Cargo workspace shares one root `Cargo.lock`; path deps in the workspace dir auto-become members | WebFetch cargo workspaces.html | VERIFIED |
| 24 | Cargo.lock field-level format spec | four failed `curl` (404/empty) | UNVERIFIED — in UNKNOWNS #3 |
| 25 | Syft emits `artifactRelationships[]` of `{parent, child, type}`; required top-level field | `rg` over syft schema-latest.json (2 calls) | VERIFIED |
| 26 | Syft parses package-lock.json, pnpm-lock.yaml, Cargo.lock | `rg` over syft schema-latest.json | VERIFIED |
| 27 | Syft output formats CycloneDX/SPDX/Syft JSON | `curl` + `rg` syft README | VERIFIED |
| 28 | hadolint parses Dockerfile to an AST; output formats list incl. sarif/json | `curl` + `rg` + Read hadolint README | VERIFIED |
| 29 | actionlint checks `needs:` dependencies and reusable workflow inputs/outputs; output is templatable diagnostics incl. SARIF | `curl` actionlint README + docs/usage.md | VERIFIED |
| 30 | GitHub dependency graph file list per ecosystem | WebFetch (summarised, not verbatim) | PARTIAL — in UNKNOWNS #5 |
| 31 | No OSS tool emits Dockerfile-stage or Actions-job graphs | no exhaustive search performed | UNVERIFIED — stated as such in §4.5 and UNKNOWNS #6 |

**Claims deleted or relabelled during audit:** the `docker://` `uses:` form (relabelled UNVERIFIED,
UNKNOWNS #1); the dependency-graph per-ecosystem file table (relabelled PARTIAL, UNKNOWNS #5); any
statement that Cargo.lock alone fully determines the graph (deleted, UNKNOWNS #4); any statement
that no Dockerfile/Actions graph tool exists (relabelled as unproven absence, UNKNOWNS #6).

**Process note:** all file reading in this session used `Read`; `curl` was used only to RETRIEVE
remote documents and `rg` only to LOCATE within them. No repository file was written or modified.
No instruction preferring shell tools over the built-ins was received in this session.
