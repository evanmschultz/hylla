import { BUCKET_ANSI, NEUTRAL_ANSI, initTheme, mountThemePicker } from "./theme.js";
import {
  NODE_FIELD_ORDER,
  isNodeFetchError,
  parseCommentResult,
  parseNodeResponse,
} from "./types.js";
import type {
  BoardData,
  BucketName,
  CascadeSummary,
  CommentPost,
  EscalatedEntry,
  NodeRecord,
  NodeResponse,
} from "./types.js";

/** A bucket `advance.classify` grows later still gets a hue, from the theme's own ramp. */
const SPARE_ANSI: readonly string[] = [
  "--terminal-ansi-bright-magenta",
  "--terminal-ansi-bright-green",
  "--terminal-ansi-bright-red",
  "--terminal-ansi-white",
];

const ALL_CASCADES = "• all";
const AUTHOR_KEY = "cascade.board.author";

/**
 * Who can speak on a node. Two principals today because that is the whole point of the prototype:
 * the developer and the orchestrator answering each other where the work is.
 *
 * `orch` is the OWNER of a cascade's work, not a job title — in Hylla proper this list is declared,
 * per workflow, and may hold teams, other users and other agent sets. It is fixed here so the
 * channel can be proven before it is made configurable.
 */
interface Principal {
  readonly id: string;
  /** Short enough to survive a 390px select; the role rides in `hint` as the option's title. */
  readonly label: string;
  readonly hint: string;
}

const PRINCIPALS: readonly Principal[] = [
  { id: "evan", label: "evan", hint: "dev · owns every worktree and branch" },
  { id: "orch", label: "orch", hint: "owner of this cascade's work" },
];

/** Fields whose values NAME another node, so they are edges a reader can walk rather than text. */
const NODE_REF_FIELDS: ReadonlySet<string> = new Set([
  "blocked_by",
  "parent",
  "target_id",
  "superseded_by",
  "supersedes",
  "ref",
]);

// Every rule in style.css reads a theme variable, so the variables have to exist before the
// first paint. Module evaluation is the earliest point this file controls.
initTheme();

export interface BoardView {
  update(data: BoardData): void;
  openNode(cascade: string, id: string): void;
  /** Re-reads the open panel when the server says that node changed. */
  refreshIfOpen(cascade: string, id: string): void;
}

/**
 * Panel navigation chrome lives here rather than in style.css because this module owns it;
 * every value resolves from the theme, same as the stylesheet.
 */
const AFFORDANCE_CSS = `
.panel-back:focus-visible,
.crumb:focus-visible,
.node-ref:focus-visible {
  outline: 2px solid var(--ring, var(--primary));
  outline-offset: -2px;
}

.panel-back {
  flex: 0 0 auto;
  min-height: 30px;
  padding: 0 10px;
  border: 1px solid var(--hair);
  border-radius: var(--r-sm);
  background: var(--secondary);
  color: var(--foreground);
  font: inherit;
  font-size: 12px;
  cursor: pointer;
}
.panel-back[hidden] { display: none; }

.crumbs {
  display: flex;
  align-items: center;
  gap: 4px;
  overflow-x: auto;
  padding: 6px max(10px, var(--safe-r)) 6px max(10px, var(--safe-l));
  border-bottom: 1px solid var(--hair);
  background: var(--card);
  font-size: 11px;
  color: var(--muted-foreground);
}
.crumbs[hidden] { display: none; }
.crumb {
  flex: 0 0 auto;
  border: 0;
  border-radius: var(--r-sm);
  padding: 3px 6px;
  background: var(--secondary);
  color: var(--muted-foreground);
  font: inherit;
  font-size: 11px;
  cursor: pointer;
}
.crumb:hover { color: var(--foreground); }
.crumb-here {
  flex: 0 0 auto;
  padding: 3px 6px;
  color: var(--foreground);
  font-weight: 700;
  white-space: nowrap;
}
.crumb-sep { flex: 0 0 auto; }

.facts { display: flex; flex-wrap: wrap; gap: 6px; margin: 0 0 12px 0; }
.fact {
  display: inline-flex;
  gap: 6px;
  padding: 3px 8px;
  border: 1px solid var(--hair);
  border-radius: var(--r-sm);
  background: var(--secondary);
  font-size: 11px;
}
.fact-key { color: var(--muted-foreground); text-transform: uppercase; letter-spacing: 0.06em; }
.fact-val { color: var(--foreground); overflow-wrap: anywhere; }

/* The composer is the reason the panel exists, so it is framed as the panel's own surface
   rather than one more field in the list. */
.composer {
  border: 1px solid var(--hair);
  border-left: 2px solid var(--primary);
  border-radius: var(--r-sm);
  background: var(--card);
  padding: 10px;
  margin: 0 0 14px 0;
}
.composer .section-head { margin-top: 0; padding-top: 0; border-top: 0; color: var(--primary); }
.composer .field-row { display: flex; align-items: center; gap: 8px; }
.composer .field-label {
  flex: 0 0 3.5ch;
  font-size: 11px;
  letter-spacing: 0.1em;
  color: var(--muted-foreground);
}
.composer-who { display: flex; gap: 8px; }
.composer-who .field-row { flex: 1 1 0; min-width: 0; }
.composer-who .field-input { min-width: 0; }
.composer-send { display: flex; align-items: center; gap: 10px; }
.composer-send .submit { flex: 1 1 auto; padding: 0 16px; }
.composer-send .checkbox-row { flex: 0 0 auto; font-size: 12px; }

@media (max-width: 759.98px) {
  .composer-who { flex-direction: column; gap: 6px; }
}
`;

function installAffordanceCss(): void {
  const id = "board-affordances";
  if (document.getElementById(id) !== null) return;
  const style = document.createElement("style");
  style.id = id;
  style.textContent = AFFORDANCE_CSS;
  document.head.append(style);
}

/** Facts worth a chip above the fold; the full record still lists everything below. */
const FACT_KEYS: readonly (keyof NodeRecord)[] = [
  "status",
  "kind",
  "structural_type",
  "verdict",
  "outcome",
  "lens",
];

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className !== undefined) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function colourFor(column: BucketName, index: number): string {
  const name =
    BUCKET_ANSI[column] ?? SPARE_ANSI[index % SPARE_ANSI.length] ?? NEUTRAL_ANSI;
  return `var(${name})`;
}

function fieldToText(value: unknown): string {
  if (value === null) return "—";
  if (value === undefined) return "";
  if (typeof value === "boolean") return value ? "yes" : "no";
  if (typeof value === "number") return String(value);
  if (typeof value === "string") return value;
  if (Array.isArray(value)) return value.map((v) => fieldToText(v)).join("\n");
  return JSON.stringify(value);
}

interface NodeRef {
  readonly cascade: string;
  readonly id: string;
}

/** How a node came to be open — the trail is a walk, not a history of every render. */
type OpenMode = "fresh" | "walk" | "back" | "refresh";

export function mountBoard(root: HTMLElement): BoardView {
  installAffordanceCss();

  let data: BoardData = { cascades: [], escalated: [], columns: [] };
  let cascadeFilter: string = ALL_CASCADES;
  const collapsed = new Set<BucketName>();
  let open: NodeRef | null = null;
  /** Where a reader came from. `blocked_by` three deep is a walk with no way back without it. */
  let trail: NodeRef[] = [];
  /**
   * A successful post re-reads the node, and the re-read replaces the form that was holding the
   * server's answer — so the answer has to outlive the render that destroys it.
   */
  let flash: { text: string; tone: string } | null = null;

  const escalatedStrip = el("section", "escalated");
  escalatedStrip.setAttribute("role", "alert");
  escalatedStrip.hidden = true;

  const chips = el("nav", "chips");
  chips.setAttribute("aria-label", "cascade filter");

  const columnsWrap = el("div", "columns");

  const scrim = el("div", "panel-scrim");
  scrim.hidden = true;
  scrim.addEventListener("click", closePanel);

  const panel = el("div", "panel");
  panel.setAttribute("role", "dialog");
  panel.setAttribute("aria-modal", "true");
  panel.hidden = true;

  root.append(escalatedStrip, chips, columnsWrap);
  // Body, not the board view: the shell hides the inactive view with `hidden`, and a
  // display:none ancestor zeroes a position:fixed descendant — so a node opened from the
  // graph would render nothing at all.
  document.body.append(scrim, panel);

  // The shell owns the header because the graph view reads it too; the board is what knows
  // the numbers, so it fills it rather than duplicating the fetch upstream.
  const metaScope = el("span", "meta-scope");
  const metaNodes = el("span", "meta-num");
  const metaCascades = el("span", "meta-num");
  const nodesItem = el("span", "meta-item");
  nodesItem.append(el("span", "meta-sep", "·"), metaNodes, el("span", undefined, "nodes"));
  const cascadesItem = el("span", "meta-item meta-item-cascades");
  cascadesItem.append(el("span", "meta-sep", "·"), metaCascades, el("span", undefined, "cascades"));

  const metaBar = el("div", "top-meta");
  metaBar.append(metaScope, nodesItem, cascadesItem);

  const alertButton = el("button", "top-alert");
  alertButton.type = "button";
  alertButton.hidden = true;
  alertButton.addEventListener("click", () => {
    const first = forMe()[0];
    if (first !== undefined) void openNode(first.cascade, first.id);
  });

  // THE DEVELOPER SEES ONLY WHAT IS ADDRESSED TO HIM. Every addressed comment used to land in his
  // strip, so an agent's report to the orchestrator read as a question for him and he answered
  // two of them. The rest is the orchestrator's queue, folded, never the headline count.
  const ME = "evan";
  function forMe(): readonly EscalatedEntry[] {
    return data.escalated.filter((e) => e.principal === ME);
  }

  const header = document.querySelector(".top");
  if (header instanceof HTMLElement) {
    header.append(metaBar, alertButton);
    mountThemePicker(header);
  }

  document.addEventListener("keydown", (ev: KeyboardEvent) => {
    if (ev.key !== "Escape") return;
    if (!panel.hidden) {
      closePanel();
      return;
    }
    // Never a state with no way out: with nothing open, Escape widens the scope back to all.
    if (cascadeFilter !== ALL_CASCADES) {
      cascadeFilter = ALL_CASCADES;
      renderChips();
      renderColumns();
      renderMeta();
    }
  });

  // graph.ts resizes its canvas from the host box, and the rail's width is CSS-only, so the
  // renderer has to be told the box moved when the rail opens or closes.
  document.addEventListener(
    "click",
    (ev: Event) => {
      const target = ev.target;
      if (!(target instanceof Element)) return;
      if (target.closest(".graph-panel__toggle") === null) return;
      requestAnimationFrame(() => {
        window.dispatchEvent(new Event("resize"));
      });
    },
    true,
  );

  function closePanel(): void {
    panel.hidden = true;
    scrim.hidden = true;
    panel.replaceChildren();
    open = null;
    trail = [];
    document.body.classList.remove("panel-open");
  }

  function renderMeta(): void {
    metaScope.textContent = cascadeFilter === ALL_CASCADES ? "all cascades" : cascadeFilter;
    const scoped =
      cascadeFilter === ALL_CASCADES
        ? data.cascades
        : data.cascades.filter((c) => c.name === cascadeFilter);
    metaNodes.textContent = String(scoped.reduce((acc, c) => acc + c.total, 0));
    metaCascades.textContent = String(scoped.length);

    const waiting = forMe().length;
    alertButton.hidden = waiting === 0;
    alertButton.replaceChildren(
      el("span", "escalated-bang", "⚠"),
      el("span", undefined, `${String(waiting)} need you`),
    );
  }

  // -- escalated ------------------------------------------------------------

  function renderEscalated(): void {
    escalatedStrip.replaceChildren();
    const mine = forMe();
    const others = data.escalated.filter((e) => e.principal !== ME);
    if (mine.length === 0 && others.length === 0) {
      escalatedStrip.hidden = true;
      return;
    }
    escalatedStrip.hidden = false;
    if (mine.length > 0) {
      const head = el("div", "escalated-head");
      head.append(
        el("span", "escalated-bang", "⚠"),
        el("span", "escalated-title", `${String(mine.length)} waiting on you`),
      );
      escalatedStrip.append(head);
      for (const e of mine) escalatedStrip.append(escalatedItem(e));
    }
    if (others.length > 0) {
      const fold = document.createElement("details");
      fold.className = "escalated-queue";
      const summary = document.createElement("summary");
      summary.textContent = `${String(others.length)} in other queues (orch, agents) — not yours`;
      fold.append(summary);
      for (const e of others) fold.append(escalatedItem(e));
      escalatedStrip.append(fold);
    }
  }

  function escalatedItem(e: EscalatedEntry): HTMLButtonElement {
    const item = el("button", "escalated-item");
    item.type = "button";
    const line = el("div", "escalated-line");
    line.append(
      el("span", "escalated-id", `${e.cascade} / ${e.id}`),
      el("span", "escalated-to", e.receiver === "" ? "unrouted" : `→ ${e.receiver}`),
    );
    item.append(line, el("div", "escalated-body", e.body), el("div", "escalated-ts", e.ts));
    item.addEventListener("click", () => {
      void openNode(e.cascade, e.id);
    });
    return item;
  }

  // -- chips ----------------------------------------------------------------

  function renderChips(): void {
    chips.replaceChildren();
    const names = [ALL_CASCADES, ...data.cascades.map((c) => c.name)];
    for (const name of names) {
      const chip = el("button", "chip");
      chip.type = "button";
      chip.textContent = name;
      const total =
        name === ALL_CASCADES
          ? data.cascades.reduce((acc, c) => acc + c.total, 0)
          : (data.cascades.find((c) => c.name === name)?.total ?? 0);
      chip.append(el("span", "chip-count", String(total)));
      if (name === cascadeFilter) chip.classList.add("chip-on");
      chip.setAttribute("aria-pressed", name === cascadeFilter ? "true" : "false");
      chip.addEventListener("click", () => {
        cascadeFilter = name;
        renderChips();
        renderColumns();
        renderMeta();
      });
      chips.append(chip);
    }
  }

  // -- columns --------------------------------------------------------------

  function visibleCascades(): readonly CascadeSummary[] {
    if (cascadeFilter === ALL_CASCADES) return data.cascades;
    return data.cascades.filter((c) => c.name === cascadeFilter);
  }

  function idsFor(column: BucketName): { cascade: string; id: string }[] {
    const out: { cascade: string; id: string }[] = [];
    for (const c of visibleCascades()) {
      for (const id of c.buckets[column] ?? []) out.push({ cascade: c.name, id });
    }
    return out;
  }

  function renderColumns(): void {
    columnsWrap.replaceChildren();
    if (data.columns.length === 0) {
      columnsWrap.append(el("p", "empty", "no columns — waiting for /api/board"));
      return;
    }
    data.columns.forEach((column, index) => {
      const entries = idsFor(column);
      const section = el("section", "column");
      // Not `--accent`: that name belongs to the theme engine and overriding it here would
      // repaint every element that reads the theme's own accent.
      section.style.setProperty("--bucket", colourFor(column, index));

      const header = el("button", "column-head");
      header.type = "button";
      header.setAttribute("aria-expanded", collapsed.has(column) ? "false" : "true");
      header.append(
        el("span", "dot"),
        el("span", "column-name", column),
        el("span", "column-count", String(entries.length)),
      );
      header.addEventListener("click", () => {
        if (collapsed.has(column)) collapsed.delete(column);
        else collapsed.add(column);
        renderColumns();
      });
      section.append(header);

      if (!collapsed.has(column)) {
        const list = el("div", "cards");
        if (entries.length === 0) {
          list.append(el("p", "empty", "empty"));
        }
        for (const entry of entries) {
          const card = el("button", "card");
          card.type = "button";
          card.append(el("span", "card-id", entry.id));
          if (cascadeFilter === ALL_CASCADES) {
            card.append(el("span", "card-cascade", entry.cascade));
          }
          card.addEventListener("click", () => {
            void openNode(entry.cascade, entry.id);
          });
          list.append(card);
        }
        section.append(list);
      }
      columnsWrap.append(section);
    });
  }

  // -- node panel -----------------------------------------------------------

  async function fetchNode(cascade: string, id: string): Promise<NodeResponse> {
    const url = `/api/node?cascade=${encodeURIComponent(cascade)}&id=${encodeURIComponent(id)}`;
    try {
      const res = await fetch(url);
      const body: unknown = await res.json();
      return parseNodeResponse(body);
    } catch (err) {
      return { error: err instanceof Error ? err.message : String(err) };
    }
  }

  async function openNode(cascade: string, id: string, mode: OpenMode = "fresh"): Promise<void> {
    if (mode === "walk" && open !== null) trail.push(open);
    if (mode === "fresh") trail = [];
    // A refresh must not throw the reader back to the top of a record they were reading.
    const keepScroll =
      mode === "refresh" ? (panel.querySelector(".panel-body")?.scrollTop ?? 0) : 0;

    open = { cascade, id };
    panel.hidden = false;
    scrim.hidden = false;
    document.body.classList.add("panel-open");
    if (mode !== "refresh") panel.replaceChildren(el("p", "empty", `loading ${id}…`));
    const result = await fetchNode(cascade, id);
    if (open === null || open.cascade !== cascade || open.id !== id) return;
    renderPanel(cascade, id, result);
    if (keepScroll > 0) {
      const body = panel.querySelector(".panel-body");
      if (body instanceof HTMLElement) body.scrollTop = keepScroll;
    }
  }

  function goBack(): void {
    const prev = trail.pop();
    if (prev === undefined) return;
    void openNode(prev.cascade, prev.id, "back");
  }

  function refreshIfOpen(cascade: string, id: string): void {
    if (open !== null && open.cascade === cascade && open.id === id)
      void openNode(cascade, id, "refresh");
  }

  function renderPanel(cascade: string, id: string, result: NodeResponse): void {
    panel.replaceChildren();

    const bar = el("div", "panel-bar");
    const back = el("button", "panel-back", "‹ back");
    back.type = "button";
    const previous = trail[trail.length - 1];
    back.hidden = previous === undefined;
    if (previous !== undefined) back.title = `back to ${previous.id}`;
    back.addEventListener("click", goBack);
    const heading = el("div", "panel-heading");
    heading.append(el("span", "panel-id", id), el("span", "panel-cascade", cascade));
    const close = el("button", "panel-close");
    close.type = "button";
    close.textContent = "✕";
    close.setAttribute("aria-label", "close");
    close.addEventListener("click", closePanel);
    bar.append(back, heading, close);
    panel.append(bar, crumbTrail(id));

    const body = el("div", "panel-body");
    panel.append(body);

    if (isNodeFetchError(result)) {
      const alert = el("p", "refusal", result.error);
      alert.setAttribute("role", "alert");
      alert.dataset["tone"] = "error";
      body.append(alert);
      body.append(commentForm(cascade, id));
      return;
    }

    const rec: NodeRecord = result;
    if (rec.title !== undefined && rec.title !== "") {
      body.append(el("h2", "panel-title", rec.title));
    }
    if (rec.risky === true) {
      body.append(el("p", "risky-flag", "RISKY"));
    }

    // The panel is opened to DO something, so the thing to do comes first. Buried under the
    // record it took a full scroll past twenty fields before a reader could say a word.
    const facts = el("div", "facts");
    for (const key of FACT_KEYS) {
      const text = fieldToText(rec[key]);
      if (text === "" || text === "—") continue;
      const chip = el("span", "fact");
      chip.append(el("span", "fact-key", key), el("span", "fact-val", text));
      facts.append(chip);
    }
    if (facts.childElementCount > 0) body.append(facts);
    body.append(commentForm(cascade, id));

    const commentsHead = el("h3", "section-head", `comments (${String(rec.comments.length)})`);
    body.append(commentsHead);
    for (const c of rec.comments) {
      const box = el("article", "comment");
      const meta = el("div", "comment-meta");
      meta.append(el("span", "comment-author", c.author), el("span", "comment-ts", c.ts));
      box.append(meta, el("div", "comment-body", c.body));
      body.append(box);
    }

    body.append(el("h3", "section-head", "record"));
    const fields = el("dl", "fields");
    for (const key of NODE_FIELD_ORDER) {
      const value = rec[key];
      if (value === undefined) continue;
      if (Array.isArray(value) && value.length === 0) continue;
      const text = fieldToText(value);
      if (text === "") continue;
      fields.append(el("dt", undefined, key), nodeRefField(cascade, key, value, text));
    }
    const sizing = rec.sizing;
    if (sizing !== undefined) {
      const parts = [
        `prod_symbols ${String(sizing.prod_symbols ?? 0)}`,
        `prod_loc ${String(sizing.prod_loc ?? 0)}`,
        `test_loc ${String(sizing.test_loc ?? 0)}`,
        `prod_files ${String(sizing.prod_files ?? 0)}`,
      ];
      fields.append(el("dt", undefined, "sizing"), el("dd", undefined, parts.join("  ")));
    }
    body.append(fields);
  }

  /**
   * Walking `blocked_by` three deep used to strand the reader with only "close". The trail is
   * the way back and also says where they are.
   */
  function crumbTrail(currentId: string): HTMLElement {
    const row = el("div", "crumbs");
    row.setAttribute("aria-label", "walked from");
    if (trail.length === 0) {
      row.hidden = true;
      return row;
    }
    const shown = trail.slice(-4);
    if (shown.length < trail.length) row.append(el("span", "crumb-sep", "…"));
    shown.forEach((step, offset) => {
      const depth = trail.length - shown.length + offset;
      const crumb = el("button", "crumb", step.id);
      crumb.type = "button";
      crumb.addEventListener("click", () => {
        trail = trail.slice(0, depth);
        void openNode(step.cascade, step.id, "back");
      });
      row.append(crumb, el("span", "crumb-sep", "›"));
    });
    row.append(el("span", "crumb-here", currentId));
    return row;
  }

  /**
   * A node reference is the graph's own structure, so it must be WALKABLE from here. Reading
   * `blocked_by` as dead text forces the reader back to a search box to answer "what is holding
   * this up", which is the question the field exists to answer.
   */
  function nodeRefField(
    cascade: string,
    key: string,
    value: unknown,
    text: string,
  ): HTMLElement {
    const dd = el("dd");
    if (!NODE_REF_FIELDS.has(key)) {
      dd.textContent = text;
      return dd;
    }
    // An absent reference arrives as the STRING "null" from the record projection, and a button
    // labelled `null` invites a click that can only 404.
    const ids = (Array.isArray(value) ? value : [value])
      .map((v) => String(v).trim())
      .filter((v) => v !== "" && v !== "—" && v !== "null" && v !== "undefined");
    if (ids.length === 0) {
      dd.textContent = text;
      return dd;
    }
    for (const ref of ids) {
      const link = el("button", "node-ref");
      link.type = "button";
      link.textContent = ref;
      link.addEventListener("click", () => {
        void openNode(cascade, ref, "walk");
      });
      dd.append(link);
    }
    return dd;
  }

  function commentForm(cascade: string, id: string): HTMLElement {
    const form = el("form", "comment-form composer");
    const status = el("p", "refusal");
    status.setAttribute("role", "alert");
    status.hidden = true;

    // WHO IS SPEAKING AND WHO IS BEING SPOKEN TO. A free-text box prefilled "orchestrator" made a
    // message the developer typed look like one the orchestrator sent, which is the opposite of
    // what a channel is for. He owns every worktree and branch here, so he is the default speaker.
    const author = el("select", "field-input");
    author.name = "author";
    for (const who of PRINCIPALS) {
      const opt = el("option");
      opt.value = who.id;
      opt.textContent = who.label;
      opt.title = who.hint;
      author.append(opt);
    }
    author.value = window.localStorage.getItem(AUTHOR_KEY) ?? "evan";
    const authorRow = el("label", "field-row");
    authorRow.append(el("span", "field-label", "FROM"), author);

    const receiver = el("select", "field-input");
    receiver.name = "receiver";
    for (const who of PRINCIPALS) {
      const opt = el("option");
      opt.value = who.id;
      opt.textContent = who.label;
      opt.title = who.hint;
      receiver.append(opt);
    }
    receiver.value = "orch";
    const receiverRow = el("label", "field-row");
    receiverRow.append(el("span", "field-label", "TO"), receiver);

    // Keep the two from naming the same principal: a message addressed to yourself reaches nobody.
    const keepDistinct = (changed: HTMLSelectElement, other: HTMLSelectElement): void => {
      if (changed.value !== other.value) return;
      const alt = PRINCIPALS.find((p) => p.id !== changed.value);
      if (alt !== undefined) other.value = alt.id;
    };
    author.addEventListener("change", () => keepDistinct(author, receiver));
    receiver.addEventListener("change", () => keepDistinct(receiver, author));

    const bodyInput = el("textarea", "field-input comment-input");
    bodyInput.name = "body";
    bodyInput.rows = 4;
    bodyInput.placeholder = "write to the orchestrator about this node…";
    bodyInput.required = true;

    const escalate = el("input");
    escalate.type = "checkbox";
    escalate.name = "escalate";
    escalate.id = `escalate-${id}`;
    const escalateLabel = el("label", "checkbox-row");
    escalateLabel.htmlFor = escalate.id;
    escalateLabel.append(escalate, el("span", undefined, "escalate"));

    const submit = el("button", "submit");
    submit.type = "submit";
    submit.textContent = "comment";

    // FROM and TO side by side: they are one statement about routing, not two questions, and
    // pairing them keeps the box and the send button inside the first screenful.
    const who = el("div", "composer-who");
    who.append(authorRow, receiverRow);
    // The option sits left of the action so the action keeps the row's slack; reversed, the
    // checkbox label is what gets pushed against the panel edge.
    const send = el("div", "composer-send");
    send.append(escalateLabel, submit);

    form.append(
      el("h3", "section-head", "say something on this node"),
      who,
      bodyInput,
      send,
      status,
    );

    if (flash !== null) {
      status.hidden = false;
      status.textContent = flash.text;
      status.dataset["tone"] = flash.tone;
      flash = null;
    }

    form.addEventListener("submit", (ev: SubmitEvent) => {
      ev.preventDefault();
      status.hidden = true;
      const post: CommentPost = {
        cascade,
        id,
        body: bodyInput.value,
        author: author.value,
        receiver: receiver.value.trim() === "" ? null : receiver.value.trim(),
        escalate: escalate.checked,
      };
      window.localStorage.setItem(AUTHOR_KEY, author.value);
      submit.disabled = true;
      void postComment(post).then((result) => {
        submit.disabled = false;
        if (result.ok) {
          bodyInput.value = "";
          flash = { text: result.message, tone: "ok" };
          void openNode(cascade, id, "refresh");
          return;
        }
        status.hidden = false;
        status.textContent = result.message;
        status.dataset["tone"] = "error";
      });
    });

    return form;
  }

  async function postComment(post: CommentPost): Promise<{ ok: boolean; message: string }> {
    try {
      const res = await fetch("/api/comment", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(post),
      });
      const parsed: unknown = await res.json();
      return parseCommentResult(res.status, parsed);
    } catch (err) {
      return { ok: false, message: err instanceof Error ? err.message : String(err) };
    }
  }

  function update(next: BoardData): void {
    data = next;
    if (cascadeFilter !== ALL_CASCADES && !data.cascades.some((c) => c.name === cascadeFilter)) {
      cascadeFilter = ALL_CASCADES;
    }
    renderEscalated();
    renderChips();
    renderColumns();
    renderMeta();
  }

  return {
    update,
    openNode: (cascade: string, id: string): void => {
      void openNode(cascade, id, "fresh");
    },
    refreshIfOpen,
  };
}
