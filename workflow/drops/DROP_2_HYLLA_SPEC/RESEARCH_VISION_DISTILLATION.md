# Research — Planning-Docs Vision Distillation (Droplet 2.2)

Distillation of design constraints from `/Users/evanschultz/Documents/Code/hylla/hylla-planning/*.md` for the rebuild's SPEC. One `##` heading per axis (a–g) so SKETCH §7.4 acceptance grep matches. Verbatim quotes carry `path:line` cites; otherwise summarized.

**Scope**: this MD informs SPEC §1 (mission + invariants), §3 (rebuild-target invariants), §4 (cross-artifact graph), §9 (cloud + auth boundary), §10 (migration), §11 (deferred). Each axis names *what must be supported* as a falsifiable design constraint; the SPEC will name *how* (or defer).

**Step 0 reconciliation**: 17 docs on disk at `hylla-planning/`; SKETCH §3.3 enumerates 17 docs; **zero drift**, no additional input docs found.

**Doc-by-doc relevance matrix** (which planning docs feed which axes):

| Doc | a | b | c | d | e | f | g |
|---|---|---|---|---|---|---|---|
| `hylla-project.md` | ✓ | ✓ | — | — | — | ✓ | ✓ |
| `hylla-architecture.md` | — | ✓ | ✓ | ✓ | ✓ | — | ✓ |
| `hylla-cloud-auth.md` | — | — | — | — | — | ✓ | — |
| `NEXT.md` | — | ✓ | — | — | — | — | ✓ |
| `README.md` | — | — | ✓ | — | ✓ | — | — |
| `github-org-followups.md` | — | — | — | — | — | ✓ | — |
| `license-server.md` | — | ✓ | — | — | — | ✓ | — |
| `hylla-investor.md` | — | — | — | — | — | ✓ | — |
| `hylla-brand-surfaces.md` | — | ✓ | ✓ | — | ✓ | — | — |
| `apple-developer-enrollment.md` | — | — | — | — | — | ✓ | ✓ |
| `renovate-setup.md` | — | — | — | — | ✓ | — | — |
| `stil-project.md` | — | ✓ | ✓ | — | ✓ | — | ✓ |
| `lykta-project.md` | — | ✓ | ✓ | — | ✓ | — | ✓ |
| `stil-mobile-chrome.md` | — | — | — | — | ✓ | ✓ | ✓ |
| `tillsyn-project.md` | — | ✓ | — | — | — | ✓ | ✓ |
| `ro-project.md` | — | — | — | — | — | ✓ | ✓ |
| `ro-email-project.md` | — | — | — | — | ✓ | ✓ | ✓ |

---

## Axis (a) — Cross-artifact graph + concept/category-edge model

The rebuild must support a graph in which nodes and edges span multiple artifact kinds (papers, code, datasets) at multiple granularities (passage / document / concept), with edges connecting them via concept / category / algorithm classifications, and with provenance + versioning first-class.

### Constraints from `hylla-project.md`

**Multi-level granularity is mandated**:

> "Hylla's graph is structured at multiple levels of granularity. The atomic unit is the **passage node** — a paragraph, equation, code function, or comparable small unit of content extracted from source material. Passage nodes aggregate hierarchically into **document nodes** (papers, repositories, books) via parent-child edges." — `hylla-project.md:107-109`

**Concept nodes are first-class and form their own hierarchy**:

> "Both passage and document nodes connect, via concept edges, to **concept nodes** — abstract ideas, methods, phenomena, or entities (e.g., 'garbage collection,' 'photosynthesis,' 'knot theory') that exist independent of any single source. Concept nodes themselves form a hierarchy of generality, with edges connecting specific concepts to more general ones." — `hylla-project.md:111-113`

**Cross-domain traversal is the load-bearing capability** (the "blue LED" / "garbage collection ↔ photosynthesis" use case):

> "This means a graph traversal from a low-level passage about Go's garbage collector can, in principle, navigate up through 'memory management,' 'computational optimization,' 'resource cycling in systems,' and eventually arrive at concepts like 'energy efficiency in biological processes' — surfacing the latent connection to photosynthesis." — `hylla-project.md:113`

**Edges are weighted hypotheses, not assertions** — the graph's truth model:

> "Connections aren't asserted as truths — they're hypotheses with weights, refined over time. The graph encodes what *might* be related; the community and ongoing analysis decide what *is*." — `hylla-project.md:115`

**Provenance + versioning are first-class data-model properties, not bolt-ons**:

> "Every node carries license metadata, ownership/credit metadata, source attribution, and confidence weight. Every edge carries timestamps, contributing-source attribution, and weight. Provenance is first-class throughout — a non-negotiable property of the data model." — `hylla-project.md:117`

**Edges evolve over time as the corpus does** (the microplastics example):

> "An early body of research claimed widespread microplastic contamination in human tissue. Subsequent work found that some of those results were artifacts of laboratory glove materials contaminating samples. Later work re-confirmed widespread contamination, but at meaningfully lower levels than initially reported. A static knowledge base captures one snapshot poorly. Hylla's graph captures the trajectory: old edges weakened when contradicted, new ones formed when new evidence appeared, the literature's evolving understanding represented faithfully as it actually evolved." — `hylla-project.md:93`

**Open question about graph versioning shape (still unresolved per dev)**:

> "**[GRAPH-VERSIONING]** Single graph with versioned edges/nodes for repo history (cleaner semantics) vs. ID references between versions (lighter storage). Working assumption: single graph with versioning, revisit if scale forces it." — `hylla-project.md:417`

### Constraints implied for the rebuild

- 1.a.1 The data model must support at least three node kinds (passage / document / concept) plus parent-child aggregation edges and concept edges; these are domain constraints, not optional schema variants.
- 1.a.2 Concept nodes must form their own DAG (specific → general) so cross-domain traversal works without loading every passage into memory.
- 1.a.3 Every node and edge carries a fixed, non-empty metadata bundle: provenance source attribution, timestamp, weight, license + ownership + credit metadata. Schema-enforced, not convention.
- 1.a.4 Edges must support weight evolution over time (strengthen / weaken as evidence accumulates) — not "edge exists vs. doesn't"; the graph stores trajectories, not snapshots.
- 1.a.5 The graph storage backend must answer cross-artifact / cross-domain queries (codebase ↔ paper, paper ↔ paper across fields) by walking concept-node intermediates — not by pre-computing edges between all artifact pairs.
- 1.a.6 Graph-versioning shape (single-graph-with-versioned-edges vs. ID-references-between-versions) is **deferred** per `hylla-project.md:417`. The SPEC names the requirement (history is queryable); the rebuild drop chooses the storage representation.
- 1.a.7 Algorithm choice (which classifier produces concept edges between codebase X and paper Y) is **deferred** per SKETCH §8.4. The SPEC names the supported edge kind + algorithm-provenance metadata field; rebuild drops choose default classifiers.

---

## Axis (b) — Three-tier model (platform / tooling / product)

Every Hylla repo declares membership in exactly one of three tiers, each with different stability and contribution semantics. The rebuild must place itself in the model, declare its tier in its README, and respect the tier's semantics in its release / dep / contribution discipline.

### Constraints from `hylla-architecture.md`

**The three tiers are normative, not descriptive** (per `hylla-architecture.md §1`):

> "Three contribution / stability tiers. Each repo declares its tier in its own README." — `hylla-architecture.md:16-17`

**Platform tier members** (stable APIs, semver, contributors expect compatibility):

> "`stil` — design tokens (TS), bindings vocabulary (TS), CSS primitives, JSON exports. The single source of truth for *every* visual decision.
> `stil-swift` — Swift Package adapter for stil. Consumed by Tillsyn macOS+iOS, ro-email, ro-browse.
> `stil-solid` — Astro+Solid adapter for stil. Phase 1 scope: primitives only (consumed by `hylla-website`). Phase 2 scope: shell components (consumed by Tillsyn Electron, Hylla Electron, Hylla hosted web).
> `lykta` — Go TUI adapter for stil. Consumed by Tillsyn TUI and (future) Hylla TUI.
> `hylla-shared` — Go module for pan-product backend code: `tokens/`, `bindings/`, `license/` (verifier), `tsnet/`, `storage/`, plus ro-only sub-packages `ro/gmail/`, `ro/webkit/`, `ro/llm/` (Tillsyn doesn't import; Go's tree-shaking handles it). `mobile/` exposes the gomobile entry for `gomobile bind` to xcframework.
> `hylla-vim` — TS vim engine bundle for WKWebView content layer. Consumed by ro-email and ro-browse for body navigation. Not used by Tillsyn (native SwiftUI nav).
> `hylla-brand` — single repo grouping: `assets/` (logos, fonts, voice/tone), `decks/` (Slidev), `emails/` (JSX-Email), `pdfs/` (Typst). All four sub-toolchains consume `stil/dist/tokens.json`. Single repo, one Renovate config, one CI matrix. License-server imports email templates from `hylla-brand/emails/`." — `hylla-architecture.md:21-27`

**Tooling tier members** (internal, less subject to external contributions):

> "`hylla-play` — the cross-tool integration playground. **One repo with sub-playgrounds**...
> `hylla-website` — Astro+Solid marketing site at hylla.io. Landing pages, pricing, sign-in, account management, Stripe Checkout, license activation page, magic-link redirect handler, blog. Has its own marketing-specific patterns (hero sections, pricing tables) that don't belong in stil.
> `license-server` — Go service. Stripe webhook listener, Ed25519 token issuer, email sender (consumes `hylla-brand/emails/`), revocation list API." — `hylla-architecture.md:31-33`

**Product tier members** (feature work, churn allowed, products evolve):

> "`tillsyn` — existing. Apache 2.0. Go daemon + TUI + (new) Swift macOS+iOS apps. Swift apps live as subdirs (`tillsyn/swift-mac/`, `tillsyn/swift-ios/`) since they're part of the Tillsyn product.
> `ro-email` — Apache 2.0. Native Swift macOS + iOS, WKWebView for email body, Linux GTK4 later.
> `ro-browse` — Native Swift macOS + iOS browser. License decision deferred (see §6.2).
> `hylla` — existing. Connection-discovery system. Desktop only." — `hylla-architecture.md:37-40`

**Tier semantics are formalized** (per `hylla-architecture.md §6.9`):

> "Platform tier (semver, RFC-for-breaking-changes), product tier (feature PRs welcome), tooling tier (internal-ish). Each repo declares tier in its README." — `hylla-architecture.md:189`

**Hylla's own tier is "Product"** per the architecture doc enumeration above (`hylla-architecture.md:40`), even though `hylla-project.md:170-181` documents Hylla's repo as a monorepo containing what would be platform-tier internals (graph engine, ingestion, MCP).

### Constraints implied for the rebuild

- 1.b.1 The rebuild's repo (`evanmschultz/hylla` or future `hylla-io/hylla`) is **product tier**: feature work, churn allowed, no semver-1.0 stability promise. SPEC §1 invariants must call this out so the rebuild's contributors don't assume platform-tier discipline.
- 1.b.2 Hylla consumes `hylla-shared` (platform tier) for pan-product backend code (tsnet, storage, license verifier). The rebuild's import surface must respect platform-tier semver — bumps gated by RFC.
- 1.b.3 Hylla consumes `lykta` (platform tier) for its future TUI per `hylla-architecture.md:24`. SPEC §8 (consumer contracts) lists Hylla TUI as a `lykta` consumer; the dependency direction is fixed.
- 1.b.4 `license-server` (tooling tier) is *not* used by Hylla per `hylla-project.md:185-186` ("license-server — for Ro and Tillsyn (sibling Hylla, Inc. products); Hylla itself doesn't use it"). The rebuild does not couple to license-server. SPEC §11 carries this as deferred / out-of-scope.
- 1.b.5 Hylla MAY have its own auth/metering surface via `hylla-cloud-auth` (axis f) — that is a separate tooling-tier service, not license-server.

---

## Axis (c) — Cross-repo dependency DAG

The rebuild's import dependencies must form a DAG that fits within `hylla-architecture.md §4`. Hylla cannot become a circular dependency for `stil` / `hylla-shared` / `lykta`; it consumes them.

### Constraints from `hylla-architecture.md §4`

**The full DAG** (per `hylla-architecture.md:96-123`):

> ```
> stil ──────┬─→ stil-swift   ─┬─→ tillsyn (swift-mac, swift-ios)
>            │                  ├─→ ro-email
>            │                  ├─→ ro-browse
>            │                  └─→ hylla-play (swift sub)
>            ├─→ stil-solid   ──┬─→ hylla-website
>            │                  └─→ hylla-play (web sub)
>            ├─→ lykta        ──→ tillsyn (TUI)
>            ├─→ hylla-brand  ──┬─→ hylla-website
>            │                  ├─→ license-server (emails subdir)
>            │                  └─→ hylla-play (decks/emails/pdfs subs)
>            └─→ hylla-play (all subs)
>
> hylla-shared ──┬─→ tillsyn (daemon, swift apps)
>                ├─→ ro-email
>                ├─→ ro-browse
>                ├─→ hylla
>                ├─→ license-server
>                └─→ hylla-play
>
> hylla-vim ─────┬─→ ro-email
>                ├─→ ro-browse
>                └─→ hylla-play
>
> hylla-brand ───┬─→ hylla-website
>                ├─→ license-server (emails)
>                └─→ hylla-play (decks, emails, pdfs)
> ```

**Hylla appears in the DAG only as a `hylla-shared` consumer** — it does NOT appear as a `stil` / `lykta` / `hylla-vim` / `hylla-brand` consumer in the as-drawn DAG, even though `hylla-architecture.md:24` states `lykta` is "Consumed by Tillsyn TUI and (future) Hylla TUI." This is one of two doc inconsistencies (see "Findings during reading" below).

**Cross-repo CI is the propagation mechanism** (per `hylla-architecture.md §7.3`):

> "Each shared repo's `.github/workflows/ci.yml` runs its own tests; on success, it dispatches `repository_dispatch` events to its consumers (per the DAG in §4). Each consumer repo has a `dispatched.yml` listening for those events; it rebuilds against the new SHA and reports back." — `hylla-architecture.md:217-218`

> "`hylla-play` is the always-green canary — every shared-repo push triggers a playground rebuild against `main`-revision." — `hylla-architecture.md:220`

### Constraints implied for the rebuild

- 1.c.1 The rebuild's `go.mod` imports `hylla-shared` (and only `hylla-shared` from the platform tier today, until `lykta` consumption lands for the TUI). Direct imports of `stil`, `stil-swift`, `stil-solid` from Hylla's Go core are forbidden — they are FE adapters.
- 1.c.2 The rebuild's CI must accept `repository_dispatch` events from `hylla-shared` and rebuild against the dispatched SHA. SPEC §10 (migration) and §7 (quality bars) carry this as a CI invariant.
- 1.c.3 The rebuild MAY publish `repository_dispatch` events to its own consumers (e.g., the future Hylla Electron app, future Hylla TUI) when it ships; SPEC §8 captures the consumer contract direction.
- 1.c.4 The rebuild MUST NOT introduce a back-edge from `hylla-shared` or `lykta` to `hylla` — the DAG forbids platform-tier consumption of product-tier code.
- 1.c.5 **Resolution needed for SPEC §4**: the as-drawn DAG omits Hylla's `lykta` consumer edge that `hylla-architecture.md:24` explicitly states. SPEC must reconcile (carry forward `lykta` as a Hylla-future-TUI dep or drop it).

---

## Axis (d) — Versioning invariants ("0.x.y forever")

Every Hylla package versions as `0.x.y` forever. The rebuild does not promise external semver-1.0 stability.

### Constraints from `hylla-architecture.md §6.3`

> "Every Hylla package versions as `0.x.y` forever. Never go to 1.0. Internal-branding-with-public-source ethos: stability matters within Hylla, but we don't promise external semver-1.0 stability we'd rather not commit to.
> `x` bumps when something may break. `y` bumps for everything else. `0` is permanent." — `hylla-architecture.md:160-163`

Reinforced in `NEXT.md:160-166` ("Conventions reminders"):

> "**Permanent 0.x.y versioning** for every Hylla package. Never go to 1.0." — `NEXT.md:164`

### Constraints implied for the rebuild

- 1.d.1 SPEC §1 (mission + invariants) must list "0.x.y forever" as a falsifiable design constraint. Verifier: any tag matching `v[1-9]+\.` on the rebuild's repo is a violation.
- 1.d.2 SPEC §3 (rebuild-target invariants) must classify "carry forward as-is" for the versioning rule — current `evanmschultz/hylla` is at `0.x.y` per dev's "Hylla is pre-MVP" stance; the rebuild keeps the rule.
- 1.d.3 Public-API breakage is allowed within the `0.x.y` regime (the `x` bump). SPEC §3 must classify each public surface ("carry forward as-is" / "redesign keeping contract" / "drop entirely") so consumers know which `x` bumps will break them.
- 1.d.4 The rebuild's CI / release tooling must enforce the rule mechanically — release scripts reject `v1.*` tags, package metadata pins to `0.x.y`. SPEC §7 (quality bars) carries this.
- 1.d.5 Hylla-internal stability (across drops within the rebuild) is still a goal — the rule is about *external* semver-1.0, not chaos engineering. SPEC §1 must distinguish.

---

## Axis (e) — Per-ecosystem workspace linking + cross-ecosystem propagation

Each language ecosystem (TypeScript / Swift / Go / Rust) has its own workspace-linking story for in-dev propagation; cross-ecosystem propagation runs via JSON contracts (`tokens.json`, `bindings.json`) read at consumer build time. The rebuild's tooling must respect this discipline.

### Constraints from `hylla-architecture.md §7`

**Per-ecosystem workspace linking** (per `hylla-architecture.md:202-207`):

> "- **TypeScript** (`stil`, `hylla-vim`, `stil-solid`, `hylla-brand/decks`, `hylla-brand/emails`): pnpm workspaces with `workspace:*` protocol when checked out under a common parent. Live propagation in dev.
> - **Swift** (`stil-swift`, `hylla-play/swift/`, Tillsyn Swift apps, ro-email, ro-browse): SPM `path:` deps + Xcode 'Add Local Package.' `binaryTarget` pointing to local xcframework path for the gomobile bridge.
> - **Go** (`hylla-shared`, `lykta`, `tillsyn` daemon): `go.work` at parent dir level, gitignored — local-dev convenience." — `hylla-architecture.md:204-207`

**Cross-ecosystem propagation** (per `hylla-architecture.md §7.2`):

> "- **Tokens** (stil → stil-swift): SPM build-tool plugin reads `stil/main/dist/tokens.json` at build time, regenerates `Sources/StilTokens/Generated.swift`. Drift = build error.
> - **Tokens** (stil → hylla-brand): each sub-toolchain has its own reader (Slidev imports `stil/dist/tokens.css`; JSX-Email inlines token values; Typst reads `tokens.json`).
> - **Go → Swift**: `mage XCFramework` runs `gomobile bind` outputting `build/HyllaCore.xcframework`. Pre-build script in playground xcworkspace, mtime-gated on Go source.
> - **TS bundle** (hylla-vim → consumers): `pnpm -C hylla-vim/main build` emits `dist/vim-engine.js`. Path-imported." — `hylla-architecture.md:210-214`

**Drift becomes a build error** (the load-bearing invariant):

> "Drift between stil and an adapter becomes a **build error in the adapter**, never a runtime bug. Schema versions on the JSON pin compatibility." — `README.md:35`

**Charm v2 import paths are normative** (per `lykta-project.md`):

> "Lykta uses Charm v2 packages exclusively. Import paths use the new vanity domain:
> ```
> import (
>     tea 'charm.land/bubbletea/v2'
>     'charm.land/bubbles/v2/list'
>     'charm.land/bubbles/v2/viewport'
>     'charm.land/lipgloss/v2'
>     'charm.land/fantasy'  // (no /v2; fantasy was created at charm.land directly)
> )
> ```" — `lykta-project.md:19-29`

> "Lykta does **not** depend on the legacy `github.com/charmbracelet/*` v1 paths." — `lykta-project.md:34`

**Renovate is the production-side propagation mechanism** (per `renovate-setup.md`):

> "Renovate is the version-bump bot we use across all Hylla repos. When a shared repo (`stil`, `stil-swift`, `hylla-shared`, `hylla-vim`, `hylla-brand`) publishes a new version, Renovate auto-PRs the bump into every consumer repo." — `renovate-setup.md:3-6`

> "Patch versions auto-merge after CI passes (no human review for `1.2.3` → `1.2.4`); Minor versions create a PR, auto-merge after CI + 1 human approval; Major versions create a PR for explicit human review (breaking changes possible)." — `stil-project.md:109-112` (echoed in `renovate-setup.md` and `lykta-project.md`)

### Constraints implied for the rebuild

- 1.e.1 The rebuild is Go; it lives in the Go-ecosystem workspace-linking model — `go.work` at parent dir level, gitignored.
- 1.e.2 The rebuild MUST consume `hylla-shared` via `go.work` in dev and via `go.mod` `require` in production. No vendored copies of `hylla-shared` code.
- 1.e.3 If the rebuild's TUI lands as a `lykta` consumer (per axis b/c), it consumes `lykta` via `go.work` in dev and via `go.mod` in production. Charm v2 paths (`charm.land/*`) are normative — the rebuild MUST NOT mix legacy `github.com/charmbracelet/*` v1 paths.
- 1.e.4 Cross-ecosystem propagation TO Hylla is N/A in the current DAG (Hylla is Go-only product tier; nobody emits a JSON contract for Hylla to consume). The rebuild does not need a `tokens.json` reader.
- 1.e.5 Cross-ecosystem propagation FROM Hylla MAY land later if the rebuild publishes its own contract for FE consumers (e.g., a `mcp-tools.json` describing the MCP tool surface). SPEC §8 (consumer contracts) carries this as a candidate; SPEC §11 carries it as deferred.
- 1.e.6 The rebuild's CI MUST integrate with Renovate's cross-repo cascade per `renovate-setup.md`. Patch-bumps from `hylla-shared` auto-merge; minor/major need review.
- 1.e.7 The rebuild MUST NOT use `gomobile bind` to expose a Swift-bridge — that is `hylla-shared`'s job per `hylla-architecture.md:25` ("`mobile/` exposes the gomobile entry"). The rebuild's mobile reach goes through `hylla-shared`, not via direct gomobile from the rebuild.
- 1.e.8 Tooling target enforcement: any change to magefile cross-repo discipline lands via `mage`-target updates, not raw `go` commands (already in main `CLAUDE.md` but reinforced by axis e's "drift = build error" discipline).

---

## Axis (f) — Cloud + auth boundary

Hylla, Inc.'s cloud-side infrastructure has two distinct services with different scaling characteristics and different security domains. The rebuild's stance toward both is well-defined and constrains how shared-corpus access works.

### Constraints from `hylla-cloud-auth.md`

**`hylla-cloud-auth` is the hot-path API gate for the hosted corpus**:

> "The auth and metering service that gates access to Hylla, Inc.'s hosted corpus (working name: Hylla Atlas / Karta — naming TBD; see hylla-project.md). Validates API keys, enforces rate limits, accumulates usage records for billing and quota management." — `hylla-cloud-auth.md:1-4`

**Distinct from the license-server**:

> "**License server** (Ro, Tillsyn): issues a signed token after Stripe payment. Verified offline by the client. Server contacted ~weekly per user. ~1.6 req/sec at scale.
> **Hylla Cloud Auth** (this service): validates API keys on every Hylla Cloud API call. Tracks usage for rate limiting and billing. Hot path. ~60 req/sec per active user, potentially thousands of active users concurrent." — `hylla-cloud-auth.md:21-22`

**API keys, not signed tokens** (workload-driven choice):

> "API keys are generated server-side, returned to customers once at creation, stored on the server only as hashes (Argon2id or similar). Customers cannot retrieve a key after initial generation; if lost, they revoke and create a new one. Keys are bearer tokens passed in `Authorization: Bearer <key>` headers. Keys carry no embedded data — they're random strings hashed for storage. This is intentionally simpler than the license server's Ed25519 model because the workload is different. Hot-path validation requires a server lookup anyway (to check rate limits and current usage), so signed tokens that could be verified offline don't add value." — `hylla-cloud-auth.md:80-84`

**Privacy is a non-negotiable design property**:

> "The service logs request metadata (timestamps, account IDs, endpoints, response codes) for operational and billing purposes. It does **not** log query content, response content, or any data about what specifically the user is querying. This is important: queries to Hylla can reveal what the user is researching, which can be sensitive (a pharma researcher's query patterns reveal R&D priorities; a journalist's queries reveal stories in progress). Hylla, Inc. designs the auth service to never see this content." — `hylla-cloud-auth.md:110-112`

**Endpoint surface**:

> "- `POST /v1/auth/validate` — validates an API key, returns rate limit status. Called on every request to the corpus service. Hot path; must be fast.
> - `POST /v1/usage/record` — records a usage event. Called by the corpus service after fulfilling a request.
> - `GET /v1/account/usage` — customer-facing endpoint for checking their current usage and limits.
> - `POST /v1/account/keys` — customer-facing endpoint for managing API keys.
> - `POST /v1/billing/checkout` — Stripe Checkout flow for upgrades, custom plans, etc.
> - `POST /v1/billing/webhook` — handles Stripe events (plan changes, payment success/failure).
> - `POST /v1/admin/...` — admin operations (token-gated): create/revoke keys for support purposes, adjust customer limits, etc." — `hylla-cloud-auth.md:41-47`

### Constraints from `hylla-project.md` (privacy + hosted-mode behavior)

**The local-vs-hosted boundary is binary**:

> "Local mode (free, runs on user's machine): hylla binary + user's own dgraph + user's own ingested data. No connection to Hylla, Inc. infrastructure required, ever.
> Hosted mode (Hylla, Inc.-operated): Same hylla binary + Hylla, Inc.'s maintained corpus + auth/metering layer. Customers query via API; auth gate is hylla-cloud-auth (separate repo)" — `hylla-project.md:131-138`

**Same binary in both modes** (the verifiability claim):

> "The local binary and the cloud-hosted version run the same code. The only difference is data and deployment configuration. Customers can verify this is true by reading the source." — `hylla-project.md:140`

**Privacy tenets** (per `hylla-project.md:202-209`):

> "- Local Hylla never reports usage to Hylla, Inc.
> - Hosted Hylla does not log query content or response content — only operational metadata needed for billing and rate limiting.
> - Anonymized telemetry, where collected, is documented and opt-in." — `hylla-project.md:205-207`

### Constraints from `apple-developer-enrollment.md` + `tillsyn-project.md` + `ro-project.md` + `ro-email-project.md` + `stil-mobile-chrome.md`

**App Store anti-steering rule applies to all Hylla iOS apps**:

> "Apple Guideline 3.1.3 / 3.1.5 forbids in-app links to external payment, so the chrome must obey one hard rule across every product:
> > **No payment UI inside any iOS app.** No 'Upgrade' buttons. No in-app browser pointed at Stripe Checkout. No clickable links that reference a checkout URL." — `stil-mobile-chrome.md:160-164`

This is a constraint on `hylla-website` (axis b: tooling tier) and on every iOS surface, NOT directly on the Hylla rebuild itself today (Hylla is desktop-only per `hylla-architecture.md:40` and per `NEXT.md`'s reading list which has Hylla in product tier with no current iOS / mobile reach). It carries forward to SPEC §11 only if the rebuild ever ships a mobile surface.

### Constraints implied for the rebuild

- 1.f.1 The rebuild's binary MUST run identically in local and hosted modes per `hylla-project.md:140` — same source, only deployment config differs. SPEC §1 invariant + §3 (rebuild-target invariants) carry this.
- 1.f.2 The rebuild's hosted-mode auth surface is the `hylla-cloud-auth` service (not license-server). SPEC §9 (cloud + auth boundary) carries the bearer-token API-key model — clients send `Authorization: Bearer <key>`, hylla-cloud-auth validates per-call.
- 1.f.3 The rebuild's binary MUST NOT log query content, response content, or per-query metadata in hosted mode per `hylla-project.md:205` + `hylla-cloud-auth.md:110-112`. SPEC §3 invariant: query content never crosses the corpus-service / auth-service boundary.
- 1.f.4 Local-mode invariant: zero network calls to Hylla, Inc. infrastructure per `hylla-project.md:133` ("No connection to Hylla, Inc. infrastructure required, ever"). SPEC §1 invariant; CI test enforces (no `hylla.io` / Hylla-controlled domain in default-config call graph).
- 1.f.5 The rebuild's API surface MUST be inspectable + documented enough that customers can verify the source matches the deployed behavior per `hylla-project.md:140`. SPEC §7 (extensibility) carries this as a transparency invariant.
- 1.f.6 Apple anti-steering rule is **not load-bearing for the rebuild** today (Hylla is desktop-only per `hylla-architecture.md:40`); SPEC §11 records it as a deferred constraint that activates if + when the rebuild ships a mobile surface.

---

## Axis (g) — Product-phase split (Apple-native first; lykta styling pass deferred)

Phase 1 is Apple-native everything; Phase 2 is OS expansion (Linux GTK4, Tillsyn Electron, Tillsyn Capacitor Android, Tillsyn TUI gets `lykta` styling pass). Until Phase 1 MVP is solid, Phase 2 work is deferred.

### Constraints from `hylla-architecture.md §2`

**Phase 1 = Apple-native everything**:

> "### 2.1 Phase 1 — Apple-native everything (current)
> - Native Swift macOS + iOS for Tillsyn, ro-email, ro-browse.
> - Brand surfaces (`hylla-brand/`) shipping for YC + investor decks + license-server emails.
> - `hylla-website` deployed as marketing + payment + account management.
> - `license-server` deployed for token issuance.
> - `stil-solid` primitives only (no shell components).
> - `lykta` deferred unless Tillsyn TUI styling work begins." — `hylla-architecture.md:46-53`

**Phase 2 = OS expansion (deferred until Phase 1 MVP is solid)**:

> "### 2.2 Phase 2 — OS expansion (deferred until Phase 1 MVP is solid)
> - `stil-solid` shell components — for Tillsyn Electron, Hylla Electron, Hylla hosted web.
> - Tillsyn Electron desktop (Windows + Linux + macOS-via-Electron-fallback).
> - Tillsyn Capacitor mobile (Android — iOS Capacitor would duplicate the Phase 1 native iOS app).
> - ro-email + ro-browse Linux paths via GTK4 + WebKitGTK + future `stil-rust`.
> - Tillsyn TUI gets `lykta` styling pass." — `hylla-architecture.md:55-61`

**Hylla's own surfaces in Phase 1 vs Phase 2**: `hylla-architecture.md §2` does not enumerate Hylla itself. `hylla-architecture.md:40` lists Hylla in product tier as "existing. Connection-discovery system. Desktop only." `hylla-project.md:144-156` enumerates Hylla's surfaces:

> "**Electron desktop app** — primary UI. Designed for non-developers... **MCP server** — first-class feature, available day one... **CLI** — basic commands for scripting and automation. Day-one feature... **TUI** — eventually, for power users and SSH workflows. Nice-to-have, not v1. **HTTP API** — for programmatic access from any language or tool." — `hylla-project.md:146-154`

**Hylla TUI is explicitly Phase 2** (per `lykta-project.md:228` and `hylla-architecture.md:24`):

> "Tillsyn TUI is the first consumer; Hylla TUI follows when Hylla TUI ships" — `lykta-project.md:228`

> "`lykta` — Go TUI adapter for stil. Consumed by Tillsyn TUI and (future) Hylla TUI." — `hylla-architecture.md:24`

### Constraints implied for the rebuild

- 1.g.1 The rebuild's Phase 1 surfaces are: CLI (day-one), MCP (day-one), Electron app (primary UI), HTTP API. TUI is Phase 2.
- 1.g.2 The rebuild's Electron app consumes `stil-solid` shell components — but per `hylla-architecture.md:52` `stil-solid` shell components are themselves Phase 2 ("`stil-solid` primitives only (no shell components)" in Phase 1). **Conflict**: Hylla's Phase 1 Electron app requires Phase 2 `stil-solid` shell components. SPEC §10 (migration) must resolve — likely "Hylla Electron is itself Phase 2."
- 1.g.3 SPEC §3 (rebuild-target invariants) must classify each Hylla surface by Phase: CLI = Phase 1, MCP = Phase 1, HTTP API = Phase 1, Electron app = Phase 2 (depends on `stil-solid` shell), TUI = Phase 2 (depends on `lykta`).
- 1.g.4 The rebuild MUST NOT depend on Phase 2 deliverables for Phase 1 invariants. CI / acceptance tests for Phase 1 ride on CLI + MCP + HTTP only.
- 1.g.5 SPEC §11 (deferred / out-of-scope) captures Hylla TUI (Phase 2) and Hylla Electron app (Phase 2) as deferred surfaces with their target consumer-of-`lykta` / consumer-of-`stil-solid-shell` contracts named but not implemented.

---

## Additional axes found

These surfaced during reading and deserve SPEC coverage even though they were not in the pre-named axes (a–g). Each is documented at smaller weight than the seven primary axes; the planner can decide whether to elevate or fold.

### h. Polyglot ingestion + ecosystem-neutral data model

`hylla-project.md`'s graph structure (passage / document / concept) is artifact-kind-agnostic — the same data model holds for "Go function passage" and "biology paper passage" and "math equation passage." This is broader than DROP_2 SKETCH §6's polyglot tree-sitter ingestion (which is the implementation seam) — it's the structural commitment that the ingestion pipeline must produce kind-neutral nodes.

> "The atomic unit is the **passage node** — a paragraph, equation, code function, or comparable small unit of content extracted from source material." — `hylla-project.md:107`

> "Hylla ingests only validated sources — peer-reviewed publications, established scientific repositories, verifiable code, government scientific output, curated datasets with clear provenance." — `hylla-project.md:71`

**Implication for the rebuild**: SPEC §6 (polyglot tree-sitter ingestion) absorbs this — the structural-node taxonomy is artifact-kind-neutral by data-model construction, not by per-language ingestion convention. Already covered by SKETCH §6 brief; surface as a constraint that the rebuild's `internal/lang/` package contracts cannot leak Go-specific assumptions.

### i. License-tier permanence ("Apache 2.0 forever, source-available never")

A repeated invariant across Hylla docs that does not fit cleanly under axes (a–g) but is load-bearing for the rebuild:

> "Apache 2.0 source for everything we ship. No proprietary license carve-outs." — `hylla-investor.md:13`

> "Apache 2.0 open source. All of it. Including the auth/metering service. Including infrastructure code." — `hylla-project.md:194`

> "**No proprietary lock-in to engineer for.** Our moat is community and execution, not legal restrictions. We will not pivot to a 'source-available' license to maximize extractable value." — `hylla-investor.md:168`

**Implication for the rebuild**: SPEC §1 (mission + invariants) carries this as a falsifiable invariant. Verifier: any drop's commit referencing a non-Apache-2.0 file under the rebuild's tree fails the check. The one exception in the broader Hylla repo set is `ro-browse` (GPL 3.0 forced by Nook fork per `hylla-architecture.md §6.2`) — that's a sibling product, not the rebuild.

### j. Profit-sharing as data-model constraint

The rebuild's data model must support profit-sharing payouts at the source level — every node carries license + ownership + credit metadata as a non-negotiable property (already cited in axis a from `hylla-project.md:117`). This is the data-model side of `hylla-project.md`'s "Profit-Sharing With Source Creators" tenet (`hylla-project.md:306-332`):

> "Hylla, Inc. shares revenue from its own training data sales and API access with creators whose work contributed." — `hylla-project.md:312`

**Implication for the rebuild**: SPEC §1 invariant — every ingested-node row in storage MUST carry source attribution + copyright-holder + author metadata. SPEC §7 (testability) — fixture corpora include attribution edge cases (anonymous contributor, deceased author, repository-without-clear-maintainer) so the data model is exercised against real complexity. Already partly covered by axis (a) constraint 1.a.3; this surfaces the *why* (financial obligation, not just academic citation hygiene).

---

## Findings during reading (drift / inconsistency notes)

These are doc-internal drifts the rebuild SPEC author should resolve up front. None are showstoppers; each is a small reconciliation task at SPEC-author time.

### Finding 1 — `hylla-architecture.md §4` DAG omits Hylla → lykta edge

`hylla-architecture.md:24` says lykta is "Consumed by Tillsyn TUI and (future) Hylla TUI." The DAG diagram at `hylla-architecture.md:96-123` shows `lykta ──→ tillsyn (TUI)` only — no Hylla edge. Either (a) Hylla TUI not yet in DAG because it's Phase 2 and the DAG enumerates Phase 1 today, or (b) doc drift. SPEC §4 must reconcile.

### Finding 2 — `hylla-project.md` predates the post-`hylla-architecture.md` pivot

`NEXT.md:226` flags `hylla-project.md` as "stale" (no Apple-only-now context). `hylla-project.md:122-129` has an architecture diagram showing `Electron app for primary UI` and `MCP server mode (--mcp flag, stdio)` and `HTTP+WebSocket API on localhost` as if all are equal-tier surfaces; `hylla-architecture.md §2` says Electron is Phase 2. SPEC §8 (consumer contracts) must capture both framings cleanly per SKETCH §1.5 ("Build-order vs primary-UI framings both captured per §1.5").

### Finding 3 — `hylla-project.md` references `v1` / `v2` framing for sponsor-funded ingestion

> "**Sponsor-funded ingestion:** removed from v1. May return in v2+ if the community helps design a system that prevents pay-to-influence dynamics." — `hylla-project.md:296`

> "This is a v2+ feature noted as a goal so the community can help design it without gaming pressure. v1 has no credit system; contributions are voluntary and motivated by the goal itself." — `hylla-project.md:370`

These are **planning-doc verbatim quotes allow-listed per SKETCH §7.8(b)**. They describe Hylla *the eventual product's* feature roadmap, NOT the rebuild-versus-prior-tree relationship the pre-MVP rule forbids. Quote with cite when the SPEC's deferred-features section needs them; do NOT propagate "v1" / "v2" framing into the rebuild's own SPEC prose.

### Finding 4 — `hylla-project.md` repo-structure section conflicts with `hylla-architecture.md`

`hylla-project.md:170-181` describes Hylla as a monorepo containing `core/`, `ingestion/`, `api/`, `mcp/`, `cli/`, `electron/`, `tui/`, `docs/`. This conflicts with `hylla-architecture.md:40` ("`hylla` — existing. Connection-discovery system. Desktop only.") + `NEXT.md` (Hylla is `evanmschultz/hylla` until module-path rename, no Electron app exists today). SPEC §2 (functional inventory) reads from the actual current Hylla tree (Agent A's `RESEARCH_HYLLA_INVENTORY.md`); `hylla-project.md`'s aspirational repo-structure is a *target*, not current state. SPEC §3 must classify per-component.

### Finding 5 — `ro-email-project.md` repo structure references `ro-shared/` which `hylla-architecture.md §6.5` explicitly merged into `hylla-shared`

Already flagged in `NEXT.md:228` as "stale." Consequence for the rebuild: when SPEC §8 lists `ro-email` as a downstream consumer, it imports from `hylla-shared/ro/...`, NOT from `ro-shared/`. SPEC §8 cites `hylla-architecture.md §6.5`, not `ro-email-project.md`'s stale layout.

---

## Premises / Evidence / Trace / Conclusion / Unknowns

**Premises**
- Planning docs at `hylla-planning/` are the durable source-of-truth per their own `hylla-architecture.md:8-10` ("When this doc and a per-product doc conflict, **this doc wins**").
- The seven named axes (a–g) are pre-stated by SKETCH §5.2; my job is to surface constraints, not relitigate axes.
- "Vision distillation, not full text reproduction" per SKETCH §5.2 scope guardrail — verbatim quotes are reserved for load-bearing claims with `path:line` cites.

**Evidence**
- 17 of 17 planning docs read end-to-end (vs. SKETCH §3.3's enumeration).
- Per-axis: 1–4 verbatim quotes from primary doc(s) plus per-axis cross-doc reinforcement. All `path:line` cited.
- Five drift findings surfaced as "Findings during reading"; each cites both conflicting docs.

**Trace**
- Step 0 disk-vs-snapshot reconciliation: zero drift.
- Heavy docs first (`hylla-architecture.md`, `hylla-project.md`, `hylla-cloud-auth.md`) — these carry the bulk of constraint weight for axes (b), (a), (f) respectively.
- Cross-axis docs (`NEXT.md`, `README.md`, `stil-project.md`, `lykta-project.md`) read for reinforcement + drift detection.
- Per-axis distillation: one `##` heading per axis with constraints-implied-for-the-rebuild numbered for sentinel-friendly grep at SPEC-author time.

**Conclusion**
The seven named axes are well-supported by the planning corpus; each has at least one verbatim load-bearing claim with cite. Three additional axes (h polyglot ingestion, i license permanence, j profit-sharing data model) surfaced and are documented under "Additional axes found" for planner / SPEC-author judgment. Five doc-drift findings deserve resolution at SPEC-author time but do not block axis distillation today.

**Unknowns**
- 1.u.1 Whether SPEC §4 should treat Hylla TUI as a Phase 1 or Phase 2 deliverable (DAG omits the edge per Finding 1; `hylla-architecture.md:24` includes it). Routes to dev / orch.
- 1.u.2 Whether the cross-artifact-graph algorithm choice is a SPEC §4 commitment or an unbinding name (per SKETCH §8.4). Already deferred; flagged for orch.
- 1.u.3 Whether `hylla-cloud-auth`'s eventual integration with the rebuild's hosted-mode binary is a Phase 1 or Phase 2 deliverable. `hylla-architecture.md §2` does not enumerate it; `hylla-project.md:127-138` describes hosted mode as if Phase 1. Routes to dev / orch.
- 1.u.4 The four "Findings during reading" entries are doc-drift; the SPEC author should pick a canonical interpretation. Routes to orch / dev for ordering.

---

## TL;DR

- T1 17/17 planning docs read; zero drift between disk and SKETCH §3.3.
- T2 All seven axes (a–g) have load-bearing planning-doc citations with `path:line`; constraints implied for the rebuild are numbered for SPEC-author sentinel grep.
- T3 Three additional axes (h polyglot ingestion, i license permanence, j profit-sharing data model) surfaced; planner judgment needed on whether to elevate.
- T4 Five drift findings (DAG omits Hylla→lykta edge; `hylla-project.md` predates `hylla-architecture.md`; `v1`/`v2` allow-listed quotes; aspirational vs. current Hylla repo structure; stale `ro-shared/` reference) are flagged for SPEC-author resolution.
- T5 Four routed Unknowns (Hylla TUI Phase 1/2; graph-algorithm SPEC commitment depth; `hylla-cloud-auth` Phase 1/2; drift-finding canonical interpretation) surface to orch / dev — no decisions taken at this layer.
