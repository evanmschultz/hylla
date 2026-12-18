import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { expect, test } from "./protocol-capture";

/**
 * Locks the readiness bound on every regex in this tree that the behavioural
 * selection admits; a literal it rejects is denied its discount and declared,
 * never bound.
 *
 * The bound is invisible to the browser tier: the component emits only two
 * readiness literals, so a summary reading `renderer: readying` never occurs at
 * runtime and dropping the lookahead reddens nothing that renders a page. The
 * property is a property of the REGULAR EXPRESSION, so it is asserted here
 * against the pattern itself, off the browser, off the backend, off the corpus —
 * anything page-bound would skip in exactly the runs that matter.
 *
 * WHAT IS BOUND IS THE PROPERTY, NOT A DECLARATION FORM. Patterns are recovered
 * by tokenizing each file and taking every regex LITERAL, so an anonymous inline
 * matcher in a struct field is checked on the same terms as a named constant,
 * and `export`, a type annotation, `let`, a rename or an unusual indent change
 * nothing. WITHIN a claimant file, selection is behavioural: a literal is in
 * scope when it accepts the summary carrying the readiness term and rejects the
 * same summary carrying a different one. That admits readiness matchers written
 * against the whole summary and excludes shape-only ones — but it ALSO excludes
 * a genuine readiness matcher anchored or scoped so it refuses the whole
 * summary, `/^renderer: ready/` among them. Selection is therefore not a
 * judgement that a literal asserts nothing, which is why an out-of-scope
 * literal is denied its discount below rather than trusted.
 *
 * WHICH FILES ARE CHECKED IS DECLARED, NOT INFERRED. Any set derived by
 * recognising readiness can only ever contain what it managed to recognise, so a
 * file it fails to recognise leaves the set, its test vanishes, and the run stays
 * green. `LEDGER` therefore names EVERY entry under this directory and gives each
 * a disposition, and `settled-summary ledger covers the spec directory` fails when
 * a file on disk carries no entry or an entry names no file. A new spec is
 * neither silently included nor silently excluded: adding one without deciding
 * FAILS. Enumeration is recursive and filters on nothing — every non-directory
 * entry is bookkept, so no extension or nesting escapes it.
 *
 * `READINESS_CLAIM` IS A ONE-WAY TRIPWIRE, NOT A SELECTOR. It runs over EVERY
 * non-fixture entry and only ever adds failures. Over a `not-readiness` file it
 * reads RAW bytes — comments and prose count, and the file declares none, so the
 * permitted residue is empty. Over a CLAIMANT it reads the comment-stripped code
 * ITSELF and discounts only a hit some BOUND-CHECKED literal WHOLLY contains,
 * because a claimant's own checked matcher and the comments explaining it are
 * readiness text by construction and would otherwise drown the signal. A literal
 * the behavioural selection leaves out buys no discount, so it cannot mask its
 * own bytes: nothing held it to the bound, and a discount granted on the
 * strength of a check that never ran is masking wearing bookkeeping's clothes.
 * The discount is a
 * CLASSIFICATION, never a removal: the sweep reads the code verbatim and
 * consults the spans, so a hit straddling a literal boundary keeps both its
 * words adjacent in what the sweep reads and is surfaced. Removing a literal's
 * bytes would take one word with the span and strand the other.
 *
 * WHAT A CLAIMANT MAY SAY IS DECLARED, NOT RECOGNISED. Recognising whether a
 * fragment of code asserts readiness is undecidable, so nothing here tries.
 * Instead every claimant declares BOTH its exact number of readable readiness
 * literals AND the exact readiness text its literals do not account for — error
 * messages, log lines, ordinary prose in strings. Both are reconciled in both
 * directions. An assertion smuggled past the tokenizer, such as
 * `toContain("renderer: ready")` or a `new RegExp` over pieces, leaves residue
 * no bound-checked literal covers and FAILS naming the file; so does a readiness
 * literal that refuses the whole summary while still spelling both words inside
 * the window. Changing it back requires editing `LEDGER`, which is a visible
 * declaration, not a silent edit.
 *
 * BOTH INSTRUMENTS ARE KEPT BECAUSE NEITHER SUBSUMES THE OTHER. The residue
 * check cannot see a matcher DELETED outright — it leaves no text — and the
 * count cannot see a matcher ADDED in a form it never recovers.
 *
 * TIER, STATED HONESTLY: `LEDGER` makes the FILE set total, and within a
 * claimant every recovered literal is either bound-checked or denied its
 * discount, so a `READINESS_CLAIM` hit inside a denied literal's bytes surfaces
 * as residue and every unaccounted
 * readiness MATCH START is declared — one entry per `renderer` position paired
 * with its lazily-nearest `ready`, not per distinct text. So a second hit
 * repeating a declared entry's bytes still has to be declared, and two
 * readiness pairs sharing one `renderer` are one entry, not two.
 * What remains uncovered is readiness asserted without both literal words
 * inside `READINESS_CLAIM`'s forty-character single-line window: split across
 * lines, assembled at runtime from fragments, routed through a variable or a
 * computed property, or spelled in any encoding that never puts those bytes
 * near each other. A denied literal spelling its own `renderer` and `ready`
 * more than forty characters apart is in that set: nothing holds it to the
 * bound, and it raises no hit to surface, so it needs no declaration and
 * arrives green. UNCOVERED TOO, and it is a masking mechanism rather than an
 * absence: an assertion whose asserting `ready` sits after a bound-checked
 * literal while the only `renderer` within the window is that literal's OWN.
 * The match
 * starting at that `renderer` terminates lazily on the literal's own `ready`,
 * wholly inside the span, so it is discounted, and the later `ready` never
 * pairs — a fresh match start needs a fresh `renderer`. THAT SET IS NOT
 * ENUMERABLE HERE and this file does not pretend otherwise — enumerating it
 * is recognising arbitrary computation, which is the reason the checks below
 * are bookkeeping rather than recognition. A non-match remains evidence of
 * nothing.
 *
 * The pattern bytes are READ OUT OF each file rather than restated: a copy held
 * here would test the copy and stay green while the specs said something else.
 * This file is declared `fixture`: its bounded and unbounded bodies are fixtures
 * for the flag tests below, not shipped matchers, so it is neither checked nor
 * tripwired. That disposition exempts a file from BOTH, and unlike `claimant` —
 * bounded by a declared count — nothing else constrains it, so `FIXTURES`
 * enumerates the whole permitted set and a second declaration fails.
 *
 * NOT LOCKED HERE: the backreference binding `rendered` to `nodes` within one
 * snapshot is a second property of those patterns, and a term renamed out of a
 * file entirely stops being a readiness claim at all, so neither is in scope.
 */

const SPEC_DIR = import.meta.dirname;

/**
 * `claimant(n, …)` = asserts renderer readiness through exactly `n` readable
 * regex literals, each bound below, and carries exactly the listed readiness
 * text outside them.
 * `fixture` = holds readiness bytes that are test material, not shipped matchers.
 * `not-readiness` = declared to assert none; the tripwire fails it if raw bytes
 * say otherwise.
 */
type Disposition = Claimant | "fixture" | "not-readiness";

/** Both reconciliations are what buy the bound; see the header for why both. */
interface Claimant {
  readonly matchers: number;
  /**
   * Every `READINESS_CLAIM` hit in the code that no BOUND-CHECKED literal
   * wholly contains, ONE ENTRY PER MATCH START, sorted — a repeat of an entry
   * already
   * listed is a separate assertion and gets its own entry. The discount is
   * CONTAINMENT, so it is a claim about BOTH endpoints: a literal discounts a
   * hit only when it starts at or before that hit AND ends at or after it.
   * A hit straddling a literal's boundary therefore lands here in EITHER
   * direction — one starting in live code and terminating inside the literal
   * as much as one starting inside and reaching out. Each entry is a REVIEWED
   * DECLARATION, never a finding that the text is harmless: benign prose and a
   * readiness literal the bound check cannot reach both land here, and declaring
   * is the only green path either has. So an entry may record a readiness read
   * the bound does not cover — visibly, in a file that must be edited to move it.
   */
  readonly unaccounted: readonly string[];
}

function claimant(
  matchers: number,
  unaccounted: readonly string[] = [],
): Claimant {
  return { matchers, unaccounted };
}

function isClaimant(disposition: Disposition): disposition is Claimant {
  return typeof disposition !== "string";
}

/**
 * Every entry under this directory, decided. Totality is what buys the property:
 * the reconciliation test below compares these keys against the recursive
 * enumeration in both directions, so a file cannot arrive or leave unnoticed.
 */
const LEDGER: Readonly<Record<string, Disposition>> = {
  "README.md": "not-readiness",
  "a11y-exit-focus.spec.ts": "not-readiness",
  "a11y-ipc.ts": "not-readiness",
  "a11y-phone.spec.ts": "not-readiness",
  "a11y-scan.ts": "not-readiness",
  "a11y-settings.spec.ts": "not-readiness",
  "a11y.spec.ts": "not-readiness",
  "ai-chat-hidden.spec.ts": "not-readiness",
  "artifacts.spec.ts": "not-readiness",
  "backend.ts": "not-readiness",
  // Its `GRAPH_ROUTES` only bridge IPC calls; it reads no renderer state.
  "bell-place.spec.ts": "not-readiness",
  "block-input-bar.spec.ts": "not-readiness",
  "board-activity-order.spec.ts": "not-readiness",
  "board-answer-header.spec.ts": "not-readiness",
  "board-answer-reconcile.spec.ts": "not-readiness",
  "board-respond-stale.spec.ts": "not-readiness",
  "board-archived-lane.spec.ts": "not-readiness",
  "board-attachments.spec.ts": "not-readiness",
  "board-card.spec.ts": "not-readiness",
  // A link's preview and full view; its "settled" is an animation, never the graph renderer.
  "board-link-view.spec.ts": "not-readiness",
  "board-load-retry.spec.ts": "not-readiness",
  // Its `ready` is the board's Ready column, never the graph renderer.
  "board-card-actions.spec.ts": "not-readiness",
  "board-card-delete.spec.ts": "not-readiness",
  "board-card-edit-draft.spec.ts": "not-readiness",
  // Its `ready` is the board's Ready column, never the graph renderer.
  "board-card-in-place.spec.ts": "not-readiness",
  "board-card-load-error.spec.ts": "not-readiness",
  "board-card-markdown.spec.ts": "not-readiness",
  "board-columns-focus.spec.ts": "not-readiness",
  "board-control-client.spec.ts": "not-readiness",
  "board-draft-asides.spec.ts": "not-readiness",
  "board-draft-refused.spec.ts": "not-readiness",
  "board-drafts-store-late.spec.ts": "not-readiness",
  "board-drafts.spec.ts": "not-readiness",
  "board-drafts.ts": "not-readiness",
  "board-edit-stale-base.spec.ts": "not-readiness",
  // Its `ready` is `document.fonts.ready`, never the graph renderer.
  "board-finder-narrow.spec.ts": "not-readiness",
  "board-fold-keys.spec.ts": "not-readiness",
  // Its `GRAPH_ROUTES` only bridge IPC calls; it reads no renderer state.
  "board-full-card.spec.ts": "not-readiness",
  // Header geometry waits for document.fonts.ready, not the graph renderer.
  "board-header-narrow.spec.ts": "not-readiness",
  "board-long-question.spec.ts": "not-readiness",
  "board-long-thread.spec.ts": "not-readiness",
  // Its `Ready` is the markup sheet's own words, never the graph renderer.
  "board-markup.spec.ts": "not-readiness",
  // Its `ready` is the board's Ready column, never the graph renderer.
  "board-nesting.spec.ts": "not-readiness",
  "board-new-attachment.spec.ts": "not-readiness",
  "board-open-card-stays.spec.ts": "not-readiness",
  "board-open-card.spec.ts": "not-readiness",
  // A card helper; it writes one card and reads no renderer state.
  "board-own-card.ts": "not-readiness",
  // A column helper; it filters the board and reads no renderer state.
  "board-own-column.ts": "not-readiness",
  // Its `Ready` is a comment's own words, never the graph renderer.
  "board-phone-compose.spec.ts": "not-readiness",
  "board-picker-many.spec.ts": "not-readiness",
  "board-poll.spec.ts": "not-readiness",
  // The board's search line against its own devserver; it reads no renderer state.
  "board-search-dock.spec.ts": "not-readiness",
  // Its `unready` names a board-search screenshot, never the graph renderer.
  "board-search-timing.spec.ts": "not-readiness",
  "board-second-question.spec.ts": "not-readiness",
  "board-send.spec.ts": "not-readiness",
  "board-send-once.spec.ts": "not-readiness",
  // Its `GRAPH_ROUTES` only bridge IPC calls; it reads no renderer state.
  "board-send-sidebar.spec.ts": "not-readiness",
  // A settings request decided on the board; it reads no renderer state.
  "board-settings-request.spec.ts": "not-readiness",
  "board-sort-filter.spec.ts": "not-readiness",
  "board-sync-seed.ts": "not-readiness",
  "board-tile.ts": "not-readiness",
  "board-touch-drag.spec.ts": "not-readiness",
  "graph-inspection-comparison.spec.ts": "not-readiness",
  "recovery-session.ts": "not-readiness",
  "recovery-store.ts": "not-readiness",
  // Its `GRAPH_ROUTES` only bridge IPC calls; it reads no renderer state.
  "board-typed-line.spec.ts": "not-readiness",
  // Its `GRAPH_ROUTES` only bridge IPC calls; it reads no renderer state.
  "board-way-back.spec.ts": "not-readiness",
  "board-window.spec.ts": "not-readiness",
  "card-box.ts": "not-readiness",
  "client-routes.spec.ts": "not-readiness",
  "concept-groups.spec.ts": "not-readiness",
  "concept-pane.spec.ts": "not-readiness",
  "concept-summary-missing.spec.ts": "not-readiness",
  "console-collectors.ts": "not-readiness",
  "console-errors.spec.ts": "not-readiness",
  "corpus-scope.ts": "not-readiness",
  "cors.spec.ts": "not-readiness",
  "editor-cut-languages.spec.ts": "not-readiness",
  "entry-head.ts": "not-readiness",
  "explorer-bridge-error.spec.ts": "not-readiness",
  "fake-keyboard.ts": "not-readiness",
  "fixtures/embedding-declaration.json": "not-readiness",
  "fixtures/reload-control.html": "not-readiness",
  // Builds a PDF naming the standard 14 fonts; it reads no renderer state.
  "fixtures/standard14Pdf.ts": "not-readiness",
  "fixtures/twelve-pages.pdf": "not-readiness",
  "fold-bars.ts": "not-readiness",
  "fonts.spec.ts": "not-readiness",
  "graph-canvas.spec.ts": "not-readiness",
  "graph-code-flow.spec.ts": "not-readiness",
  // Opens the ingest form and checks the canvas box; it reads no renderer state.
  "graph-frame.ts": "not-readiness",
  "graph-data.spec.ts": claimant(1),
  "graph-nav-breakpoints.spec.ts": "not-readiness",
  "graph-reachable.spec.ts": "not-readiness",
  // Seam flag plus parsed word, not a literal the bound can range over.
  // Third entry: a `rendererReady` identifier reaching into the matcher that
  // follows it. Its own bytes are the matcher's; the reaching half asserts nothing.
  "graph-scale.spec.ts": claimant(2, [
    "renderer not ready",
    "rendererReady || !observed.ready",
    "rendererReady: /renderer:\\s*ready",
  ]),
  "graph.spec.ts": claimant(1),
  "hover-sweep.ts": "not-readiness",
  "ingest-refuse.spec.ts": "not-readiness",
  "ingest-wait.spec.ts": "not-readiness",
  // A manual look script, not a tier spec; its wait still reads readiness.
  "hud-look.mjs": claimant(1),
  "hylla-views.spec.ts": "not-readiness",
  "kanban-reachable.spec.ts": "not-readiness",
  "kanban.spec.ts": "not-readiness",
  "keyring-toast.spec.ts": "not-readiness",
  "launch-command-dialog.spec.ts": "not-readiness",
  "link-picker-filters.spec.ts": "not-readiness",
  "link-picker-words.spec.ts": "not-readiness",
  "listen-refused.spec.ts": "not-readiness",
  "mount/boardFinder.tsx": "not-readiness",
  // Mounts a card's files with a stand-in desk; it reads no renderer state.
  "mount/cardFiles.tsx": "not-readiness",
  "mount/cardThread.tsx": "not-readiness",
  "mount/compose.tsx": "not-readiness",
  "mount/editorProbe.tsx": "not-readiness",
  "mount/explorerBridgeError.html": "not-readiness",
  "mount/explorerBridgeError.tsx": "not-readiness",
  "mount/keyboardBar.tsx": "not-readiness",
  // Mounts the markup sheet over a real PDF; it reads no renderer state.
  "mount/markupSheet.tsx": "not-readiness",
  "mount/phoneDrawer.tsx": "not-readiness",
  "mount/phoneFiles.tsx": "not-readiness",
  "mount/phoneNav.tsx": "not-readiness",
  // Mounts the desktop's editor stack on one file; it reads no renderer state.
  "mount/plainEditor.tsx": "not-readiness",
  // Mounts the graph page for a removed device; it reads no renderer state.
  "mount/removedSurfaces.tsx": "not-readiness",
  // Mounts the phone tab bar under a page; it reads no renderer state.
  "mount/tabBar.tsx": "not-readiness",
  "mount/settingsSheet.tsx": "not-readiness",
  "mount/statusBar.tsx": "not-readiness",
  "mount/terminalCover.tsx": "not-readiness",
  "mount/terminalEdit.tsx": "not-readiness",
  "mount/terminalEditIpc.ts": "not-readiness",
  "mount/terminalKeys.tsx": "not-readiness",
  "mount/terminalOwner.tsx": "not-readiness",
  "mount/terminalSelect.tsx": "not-readiness",
  "mount/terminalTouchSelect.tsx": "not-readiness",
  // Its `ready` is `document.fonts.ready`, never the graph renderer.
  "mouse-own-phone-terminal-select.spec.ts": "not-readiness",
  "palette-focus.spec.ts": "not-readiness",
  "palette.ts": "not-readiness",
  "panel-sizes.spec.ts": "not-readiness",
  "phone-board-hold.spec.ts": "not-readiness",
  // Its `ready` is `document.fonts.ready`, never the graph renderer.
  "phone-card-files-entropy.spec.ts": "not-readiness",
  // Its `ready` is `document.fonts.ready`, never the graph renderer.
  "phone-card-files.spec.ts": "not-readiness",
  "phone-compose.spec.ts": "not-readiness",
  // Its `ready` is `document.fonts.ready`, never the graph renderer.
  "phone-files.spec.ts": "not-readiness",
  "phone-keyboard-bar.spec.ts": "not-readiness",
  "phone-keyboard-typing.spec.ts": "not-readiness",
  // The board's `[[` picker on a phone; it reads no renderer state.
  "phone-link-picker.spec.ts": "not-readiness",
  "phone-link-refused.spec.ts": "not-readiness",
  "phone-markup-pdf.spec.ts": "not-readiness",
  "owned-long-card.ts": "not-readiness",
  "owned-long-card.spec.ts": "not-readiness",
  // Its `ready` is `document.fonts.ready`, never the graph renderer.
  "own-phone-terminal-select.spec.ts": "not-readiness",
  "phone-nav.spec.ts": "not-readiness",
  "phone-select-copy.spec.ts": "not-readiness",
  "phone-status-strip.spec.ts": "not-readiness",
  "phone-terminal-cover.spec.ts": "not-readiness",
  "phone-terminal-drag.spec.ts": "not-readiness",
  // Its `ready` is `document.fonts.ready`, never the graph renderer.
  "phone-terminal-edit.spec.ts": "not-readiness",
  "phone-terminal-keys.spec.ts": "not-readiness",
  // Its `ready` is `document.fonts.ready`, never the graph renderer.
  "phone-terminal-select.spec.ts": "not-readiness",
  "phone-terminal-typing.spec.ts": "not-readiness",
  "phone-to-list-close.spec.ts": "not-readiness",
  // Its `ready` is `document.fonts.ready`, never the graph renderer.
  "phone-text-sizes.spec.ts": "not-readiness",
  "phone-vite.ts": "not-readiness",
  "picture.ts": "not-readiness",
  "press-on.ts": "not-readiness",
  "protocol-capture.spec.ts": "not-readiness",
  "protocol-capture.ts": "not-readiness",
  // The anchored entry is a readiness literal the bound check cannot reach. It is
  // declared, not blessed: the declaration is what a dropped bound-check filter
  // would silently invalidate.
  "readiness-bound-lock.ts": claimant(1, ["renderer:\\s*ready"]),
  // Its `ready` is `document.fonts.ready`, never the graph renderer.
  "replay-own-phone-terminal-select.spec.ts": "not-readiness",
  // Its `GRAPH_ROUTES` only bridge IPC calls; it reads no renderer state.
  "resize-loop.spec.ts": "not-readiness",
  // The database helper supplies a skip reason, not renderer evidence.
  "retired-fixture.ts": "not-readiness",
  "run-workflow.spec.ts": "not-readiness",
  "search.spec.ts": "not-readiness",
  "select-option.ts": "not-readiness",
  // A node driver for `hylla serve` over stdio; it reads no renderer state.
  "serve-session.ts": "not-readiness",
  "settings-about.spec.ts": "not-readiness",
  "settings-algo-models.spec.ts": "not-readiness",
  "settings-attachment-limit.spec.ts": "not-readiness",
  "settings-board-search.spec.ts": "not-readiness",
  "settings-concept-thresholds.spec.ts": "not-readiness",
  "settings-embedding-route.spec.ts": "not-readiness",
  "settings-harness.spec.ts": "not-readiness",
  "settings-models.spec.ts": "not-readiness",
  "settings-prompts.spec.ts": "not-readiness",
  "settings-search.spec.ts": "not-readiness",
  "settings-shipped-defaults.spec.ts": "not-readiness",
  "settings-trust.spec.ts": "not-readiness",
  "settled-summary.spec.ts": "fixture",
  "sidebars.spec.ts": "not-readiness",
  "smoke.spec.ts": "not-readiness",
  "standalone-repo.ts": "not-readiness",
  // Its `ready` is `document.fonts.ready`, never the graph renderer.
  "status-bar-path.spec.ts": "not-readiness",
  "steady.ts": "not-readiness",
  "strict-page.ts": "not-readiness",
  "tauri-ipc-mock.spec.ts": "not-readiness",
  "tauri-ipc-mock.ts": "not-readiness",
  "tauri-shell-bridge.spec.ts": "not-readiness",
  "tauri-shell-bridge.ts": "not-readiness",
  "tauri-stub.ts": "not-readiness",
  "terminal-cover-focus.spec.ts": "not-readiness",
  "text-roles.spec.ts": "not-readiness",
  "transport-timeout.spec.ts": "not-readiness",
  "trust-gate.spec.ts": "not-readiness",
  "trust.spec.ts": "not-readiness",
  "typed-line.ts": "not-readiness",
  // Presses a view's Minimize or To sidebar; it reads no renderer state.
  "view-dock.ts": "not-readiness",
  "vite-warm-entry.spec.ts": "not-readiness",
  "work-writes.ts": "not-readiness",
  "zoom.spec.ts": "not-readiness",
};

/**
 * The whole permitted `fixture` set. That disposition exempts a file from the
 * scan AND the tripwire, so an undeclared one escapes both silently; only this
 * file qualifies, because only it holds readiness bytes as test material.
 */
const FIXTURES: readonly string[] = ["settled-summary.spec.ts"];

/** A settled summary whose readiness term is `term`, in the emitted shape. */
function summary(term: string): string {
  return `nodes: 12 · edges: 30 · rendered: 12 · renderer: ${term}`;
}

const READY = "ready";

/** Shares no prefix with the readiness term, so a shape-only matcher takes both. */
const FOREIGN = "settling";

/** The class the bound must exclude; its complement must still read as settled. */
const WORD_CHARACTER = /[\w-]/;

/**
 * Bounded single-line proximity probe: both literal words within forty
 * characters on one line. It SELECTS nothing — it only ever adds failures, over
 * `not-readiness` raw bytes and over claimant residue alike.
 */
const READINESS_CLAIM = /renderer[^\n]{0,40}?ready/;

const REGEX_MAY_FOLLOW = new Set("([,=:!&|?{};+-*%^~<>".split(""));

const REGEX_MAY_FOLLOW_WORD = new Set([
  "return",
  "typeof",
  "instanceof",
  "in",
  "of",
  "new",
  "delete",
  "void",
  "do",
  "else",
  "case",
  "yield",
  "await",
]);

interface RegexSpan {
  readonly body: string;
  readonly flags: string;
  readonly end: number;
}

/**
 * A `/` opens a regex only where a value may begin. Without this a divisor reads
 * as a pattern and swallows the rest of the line.
 */
function regexMayStart(prev: string, word: string): boolean {
  return (
    prev === "" || REGEX_MAY_FOLLOW.has(prev) || REGEX_MAY_FOLLOW_WORD.has(word)
  );
}

/** A `/` inside a character class is literal, and a newline ends the candidate. */
function readRegex(source: string, start: number): RegexSpan | null {
  let i = start + 1;
  let inClass = false;
  while (i < source.length) {
    const c = source[i];
    if (c === "\n") return null;
    if (c === "\\") {
      i += 2;
      continue;
    }
    if (c === "[") inClass = true;
    else if (c === "]") inClass = false;
    else if (c === "/" && !inClass) break;
    i += 1;
  }
  if (source[i] !== "/") return null;
  const body = source.slice(start + 1, i);
  if (body.length === 0) return null;
  let end = i + 1;
  while (end < source.length && /[dgimsuvy]/.test(source[end])) end += 1;
  return { body, flags: source.slice(i + 1, end), end };
}

/**
 * Half-open `code` offsets of one recovered literal, delimiters and flags
 * included, carried WITH the compiled pattern. One array, so the bound check and
 * the discount cannot come to disagree about which literals they are talking
 * about.
 */
interface LiteralSpan {
  readonly start: number;
  readonly end: number;
  readonly pattern: RegExp;
}

interface Scanned {
  /** Comments removed, line structure preserved; every other byte verbatim. */
  readonly code: string;
  /**
   * Where each recovered literal sits in `code`. The sweep reads `code` itself
   * and consults these, so a literal's own bytes are discounted WITHOUT being
   * removed: a claimant's checked matcher is not a hit, and a hit half inside it
   * still is one.
   */
  readonly literals: readonly LiteralSpan[];
}

/**
 * Reads a file the way the language does. A stripper matching `/*` against the
 * next `*\/` anywhere deletes across a glob written in a string; a line anchor
 * counts a declaration quoted inside a template as code. Both are decided here
 * by CONTEXT, so neither a string nor a template can move or hide a declaration.
 */
function scan(source: string, file: string): Scanned {
  const code: string[] = [];
  let offset = 0;
  const emit = (text: string): void => {
    code.push(text);
    offset += text.length;
  };
  const literals: LiteralSpan[] = [];
  const nesting: Array<{ template: boolean; depth: number }> = [];
  let prev = "";
  let word = "";
  let i = 0;

  while (i < source.length) {
    const top = nesting[nesting.length - 1];
    const c = source[i];

    if (top?.template) {
      if (c === "\\") {
        emit(source.slice(i, i + 2));
        i += 2;
      } else if (c === "`") {
        nesting.pop();
        emit(c);
        i += 1;
        prev = c;
        word = "";
      } else if (c === "$" && source[i + 1] === "{") {
        nesting.push({ template: false, depth: 0 });
        emit("${");
        i += 2;
        prev = "{";
        word = "";
      } else {
        emit(c);
        i += 1;
      }
      continue;
    }

    if (c === "/" && source[i + 1] === "/") {
      while (i < source.length && source[i] !== "\n") i += 1;
      continue;
    }

    if (c === "/" && source[i + 1] === "*") {
      const close = source.indexOf("*/", i + 2);
      if (close < 0) throw new Error(`${file}: unterminated block comment`);
      for (const ch of source.slice(i, close + 2)) if (ch === "\n") emit("\n");
      i = close + 2;
      continue;
    }

    if (c === '"' || c === "'") {
      const start = i;
      i += 1;
      while (i < source.length && source[i] !== c)
        i += source[i] === "\\" ? 2 : 1;
      if (i >= source.length)
        throw new Error(`${file}: unterminated string literal`);
      i += 1;
      emit(source.slice(start, i));
      prev = c;
      word = "";
      continue;
    }

    if (c === "`") {
      nesting.push({ template: true, depth: 0 });
      emit(c);
      i += 1;
      prev = c;
      word = "";
      continue;
    }

    if (c === "/" && regexMayStart(prev, word)) {
      const span = readRegex(source, i);
      if (span) {
        const start = offset;
        emit(source.slice(i, span.end));
        let pattern: RegExp;
        try {
          pattern = new RegExp(span.body, span.flags);
        } catch (cause) {
          throw new Error(
            `${file}: unreadable regex literal /${span.body}/${span.flags}`,
            { cause },
          );
        }
        literals.push({ start, end: offset, pattern });
        i = span.end;
        prev = "/";
        word = "";
        continue;
      }
    }

    if (top && !top.template) {
      if (c === "{") top.depth += 1;
      else if (c === "}") {
        if (top.depth === 0) {
          nesting.pop();
          emit(c);
          i += 1;
          prev = c;
          word = "";
          continue;
        }
        top.depth -= 1;
      }
    }

    emit(c);
    i += 1;
    if (!/\s/.test(c)) {
      prev = c;
      word = /[\w$]/.test(c) ? word + c : "";
    }
  }

  return { code: code.join(""), literals };
}

function sourceOf(file: string): string {
  return readFileSync(path.join(SPEC_DIR, file), "utf8");
}

/**
 * `g` and `y` are stripped because they make `test` advance `lastIndex`: a later
 * probe would answer from a cursor rather than from the body, and a pattern that
 * genuinely admits a longer readiness word would pass.
 */
function stateless(pattern: RegExp): RegExp {
  return new RegExp(pattern.source, pattern.flags.replace(/[gy]/g, ""));
}

/** In scope when the readiness TERM decides the match, not merely the shape. */
function readsReadiness(pattern: RegExp): boolean {
  const flat = stateless(pattern);
  return flat.test(summary(READY)) && !flat.test(summary(FOREIGN));
}

/** Every non-directory entry under `dir`, POSIX-relative, recursively. */
function entriesUnder(dir: string, prefix = ""): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const rel = prefix === "" ? entry.name : `${prefix}/${entry.name}`;
    if (entry.isDirectory())
      out.push(...entriesUnder(path.join(dir, entry.name), rel));
    else out.push(rel);
  }
  return out.sort();
}

function declaredAs(disposition: "fixture" | "not-readiness"): string[] {
  return Object.keys(LEDGER)
    .filter((name) => LEDGER[name] === disposition)
    .sort();
}

/** Each claimant paired with everything its entry declares. */
function claimants(): Array<readonly [string, Claimant]> {
  return Object.entries(LEDGER)
    .filter((entry): entry is [string, Claimant] => isClaimant(entry[1]))
    .map(([file, disposition]) => [file, disposition] as const)
    .sort((a, b) => a[0].localeCompare(b[0]));
}

/**
 * Readiness text no BOUND-CHECKED literal wholly contains, one entry per MATCH
 * START, sorted. Only a literal `readsReadiness` admits discounts anything: a
 * literal the bound check never sees has been held to nothing, so letting its
 * span cover its own bytes would retire the one signal left. The discounting set
 * and the checked set are the SAME predicate over the SAME array, so neither can
 * drift into covering what the other skipped.
 * Keyed on match starts rather than distinct texts because the
 * accounting claim ranges over them: collapsing equal texts would let a second,
 * genuinely asserting hit ride in on an already-declared benign entry. The
 * containment test consults BOTH endpoints, so a hit straddling a span in
 * either direction survives it. Starts step one byte at a time
 * rather than resuming past each hit, so overlapping hits are EACH classified
 * against the spans instead of only the leftmost. Comments are out of scope —
 * a comment asserts nothing, and requiring every explanatory sentence to be
 * declared would bury the one hit that matters.
 */
function unaccountedReadiness(scanned: Scanned): string[] {
  const sweep = new RegExp(READINESS_CLAIM.source, "g");
  const checked = scanned.literals.filter((span) =>
    readsReadiness(span.pattern),
  );
  const surfaced: string[] = [];
  let from = 0;
  while (from < scanned.code.length) {
    sweep.lastIndex = from;
    const hit = sweep.exec(scanned.code);
    if (hit === null) break;
    const start = hit.index;
    const end = start + hit[0].length;
    if (!checked.some((span) => span.start <= start && end <= span.end)) {
      surfaced.push(hit[0]);
    }
    from = start + 1;
  }
  return surfaced.sort();
}

/**
 * Every way `pattern` breaks the bound, over the whole printable-ASCII
 * terminator range rather than a couple of sampled words.
 */
function violations(pattern: RegExp): string[] {
  const flat = stateless(pattern);
  const found: string[] = [];
  if (!flat.test(summary(READY))) {
    found.push("bare readiness word not read as settled");
  }
  for (let point = 0x20; point <= 0x7e; point += 1) {
    const suffix = String.fromCharCode(point);
    const settled = flat.test(summary(`${READY}${suffix}`));
    if (WORD_CHARACTER.test(suffix) && settled) {
      found.push(`\`${READY}${suffix}\` read as settled`);
    }
    if (!WORD_CHARACTER.test(suffix) && !settled) {
      found.push(`\`${READY}${suffix}\` not read as settled`);
    }
  }
  return found;
}

/** Bounded and unbounded bodies, byte-identical apart from the lookahead. */
const BOUNDED = String.raw`nodes:\s*([1-9]\d*)\s*·\s*edges:\s*\d+\s*·\s*rendered:\s*\1\s*·\s*renderer:\s*ready(?![\w-])`;
const UNBOUNDED = String.raw`nodes:\s*([1-9]\d*)\s*·\s*edges:\s*\d+\s*·\s*rendered:\s*\1\s*·\s*renderer:\s*ready`;

/** The flags that carry a cursor, plus the flagless control. */
const STATEFUL_FLAGS = ["", "g", "y"];

/**
 * What the tripwire would say about an undeclared file, so the failure names
 * the decision rather than only the file. A hint, never an entry: the reader
 * still opens the file and decides, because a clean probe is evidence of
 * nothing.
 */
function undeclaredHint(file: string): string {
  const hit = READINESS_CLAIM.exec(sourceOf(file));
  return hit === null
    ? `${file}: no readiness bytes; if reading it confirms it asserts no renderer readiness, add "${file}": "not-readiness"`
    : `${file}: reads ${JSON.stringify(hit[0])}; declare claimant(<matchers>, [<unaccounted>]), or rewrite it if it is not a readiness read`;
}

test("settled-summary ledger covers the spec directory", () => {
  const onDisk = entriesUnder(SPEC_DIR);
  const declared = Object.keys(LEDGER).sort();
  const undeclared = onDisk.filter((name) => !(name in LEDGER));
  expect(
    undeclared,
    `spec files with no disposition in settled-summary.spec.ts's LEDGER; decide each:\n${undeclared.map(undeclaredHint).join("\n")}`,
  ).toEqual([]);
  expect(
    declared.filter((name) => !onDisk.includes(name)),
    "LEDGER entries naming no file; drop them",
  ).toEqual([]);
  const declaredClaimants = claimants();
  expect(
    declaredClaimants.length,
    "no claimant declared; this check would assert nothing",
  ).toBeGreaterThan(0);
  expect(
    declaredClaimants
      .filter(([, declared]) => declared.matchers < 1)
      .map(([file]) => file),
    "claimants declaring no matcher; the bound would assert nothing about them",
  ).toEqual([]);
});

test("the fixture disposition names only the permitted files", () => {
  expect(
    declaredAs("fixture"),
    "fixture exempts a file from both the scan and the tripwire; nothing else would check it",
  ).toEqual([...FIXTURES]);
});

test("no not-readiness file reads renderer readiness", () => {
  const tripped = declaredAs("not-readiness").filter((file) =>
    READINESS_CLAIM.test(sourceOf(file)),
  );
  expect(
    tripped,
    "declared not-readiness but reads renderer readiness",
  ).toEqual([]);
});

for (const [file, declared] of claimants()) {
  test(`settled-summary readiness text is accounted for in ${file}`, () => {
    expect(
      unaccountedReadiness(scan(sourceOf(file), file)),
      `${file}: readiness text no bound-checked regex literal accounts for. An assertion the tokenizer cannot recover — \`toContain\`, \`new RegExp\` over pieces — lands here, as does a readiness literal the bound check excludes, such as one anchored so it refuses the whole summary. Declaring it in LEDGER is the only green path; the entry RECORDS the read rather than blessing it`,
    ).toEqual([...declared.unaccounted]);
  });

  test(`settled-summary readiness bound holds in ${file}`, () => {
    const readiness = scan(sourceOf(file), file)
      .literals.map((span) => span.pattern)
      .filter(readsReadiness);
    expect(
      readiness.length,
      `${file}: LEDGER declares ${declared.matchers} readable readiness literal(s); a deleted matcher lands here, leaving no residue for the accounting check above`,
    ).toBe(declared.matchers);
    for (const pattern of readiness) {
      expect(
        violations(pattern),
        `${file}: /${pattern.source}/${pattern.flags}`,
      ).toEqual([]);
    }
  });
}

for (const flags of STATEFUL_FLAGS) {
  test(`an unbounded body is refused with flags \`${flags}\``, () => {
    expect(
      violations(new RegExp(UNBOUNDED, flags)),
      "unbounded body accepted",
    ).not.toEqual([]);
  });

  test(`a bounded body is accepted with flags \`${flags}\``, () => {
    expect(
      violations(new RegExp(BOUNDED, flags)),
      "bounded body rejected",
    ).toEqual([]);
  });
}
