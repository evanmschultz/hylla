/**
 * Plan view: PLANNING.md as a graph (DL-468 item 6). Two layouts, the chain
 * lit up and down, pin, and left-is-up arrow navigation (DL-468 items 2-4).
 * Nothing happens on hover (DL-469 item 3): a first click shows the node's
 * box and lights its chain, a second click on the same node pins it. An
 * options panel tries what Hylla's graph views may need; every switch is
 * logged in the md, and "This should be in Hylla" records the ones that earn
 * a place.
 */

import {
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  useTransition,
} from "react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Kbd } from "@/components/ui/kbd";
import { type CanvasHandle, type Insets, PlanCosmosCanvas, type PlanClusters } from "@/features/graph/PlanCosmosCanvas";
import { SPACE_SIZE } from "@/features/graph/toCosmos";
import { toGraphology } from "@/features/graph/toGraphology";
import { cn } from "@/lib/utils";
import {
  BOTH,
  type EdgeKind,
  fetchGraph,
  fetchHashes,
  fetchPhoneLink,
  type PhoneLink,
  type PlanData,
  type PlanNode,
  postPicture,
  postWrite,
  ViewMissing,
  WriteError,
  type WritePath,
} from "./api";
import { buildIndex, byDistance, type Chain, chainOf, throughHubs, waitsOf } from "./chain";
import { planChains } from "./chains";
import { FlowCanvas } from "./FlowCanvas";
import { AREA_GAP, FlowCycleError, type FlowDir, flowLayoutChains, flowLayoutParts } from "./flowLayout";
import { nodeKind, planPalette } from "./kinds";
import { FILE_LINK, IMAGE_PATH, type Known, Markdown } from "./Markdown";
import { type Draft, EMPTY_DRAFT, NodeBox } from "./NodeBox";
import { type OptionChange, OptionsPanel } from "./OptionsPanel";
import { type HeldPicture, holdPicture, PictureAttach, pastedFile } from "./PictureAttach";
import { deriveView, loadOptions, maxDepth, saveOptions, sectionOf, type ViewOptions } from "./options";
import { drawnKinds, planCosmos, toView } from "./planCosmos";

const POLL_MS = 2000;
/** The knowledge graph's room per chain, in cosmos space units: a chain of n takes a disc of this times √n. */
const CHAIN_DISC = 10;
/** How hard a point pulls to its chain's place: enough to keep chains apart, little enough to leave each its own shape. */
const CHAIN_PULL = 0.06;
const BOX_W = 340;
/** The box stops this far above the canvas bottom, so the zoom buttons stay in reach. */
const ZOOM_BAR_H = 72;
/** Below this width the side list folds away and the box becomes a bottom sheet. */
const NARROW_QUERY = "(max-width: 700px)";
/**
 * The docked box needs this much graph left beside it: a node at a click's
 * zoom (236 × 0.8 = 189 px) with the 40 px framing margin each side. With
 * less, the box is a bottom sheet there too, so the clicked node is never cut
 * at the graph's edge.
 */
const DOCK_MIN_FREE = 280;
const DARK_QUERY = "(prefers-color-scheme: dark)";
const THEME_KEY = "planview-theme";
/** Which md the page shows: a served md's key, or "both". */
const VIEW_KEY = "planview-source";
/** Hylla's own colours: Catppuccin, Mocha when dark, Latte when light (app/src/modules/theme/themes/catppuccin.ts). */
const THEME_BG = { dark: "#1e1e2e", light: "#eff1f5" } as const;

type ThemePref = "system" | "light" | "dark";

function subscribeQuery(query: string): (onChange: () => void) => () => void {
  return (onChange) => {
    const m = window.matchMedia(query);
    m.addEventListener("change", onChange);
    return () => m.removeEventListener("change", onChange);
  };
}

const subscribeNarrow = subscribeQuery(NARROW_QUERY);

function useNarrow(): boolean {
  return useSyncExternalStore(subscribeNarrow, () => window.matchMedia(NARROW_QUERY).matches);
}

/**
 * The part of the page not under an on-screen keyboard. iOS Safari keeps the
 * layout viewport when the keyboard opens and only the visual viewport
 * shrinks, so the page follows the visual one and the bottom bar stays above
 * the keys.
 */
function useVisualViewport(): { height: number | null; top: number } {
  const [vv, setVv] = useState<{ height: number | null; top: number }>({ height: null, top: 0 });
  useEffect(() => {
    const v = window.visualViewport;
    if (!v) return;
    const sync = () => setVv({ height: v.height, top: v.offsetTop });
    sync();
    v.addEventListener("resize", sync);
    v.addEventListener("scroll", sync);
    return () => {
      v.removeEventListener("resize", sync);
      v.removeEventListener("scroll", sync);
    };
  }, []);
  return vv;
}

function readViewPref(): string | null {
  try {
    return localStorage.getItem(VIEW_KEY);
  } catch {
    return null;
  }
}

function saveViewPref(view: string): void {
  try {
    localStorage.setItem(VIEW_KEY, view);
  } catch {
    // A browser that blocks storage keeps the choice for this visit only.
  }
}

/** Nothing chosen yet: Hylla's default, Catppuccin Mocha. */
function readThemePref(): ThemePref {
  try {
    const v = localStorage.getItem(THEME_KEY);
    return v === "light" || v === "system" ? v : "dark";
  } catch {
    return "dark";
  }
}

function paintTheme(theme: "light" | "dark"): void {
  const root = document.documentElement;
  if (root.classList.contains(theme) && root.style.colorScheme === theme) return;
  root.classList.remove("light", "dark");
  root.classList.add(theme);
  root.style.colorScheme = theme;
  root.style.backgroundColor = THEME_BG[theme];
}

/** Each choice is saved for this browser; "System" follows the system setting live. */
function useTheme(): [ThemePref, (p: ThemePref) => void, "light" | "dark"] {
  const [pref, setPref] = useState<ThemePref>(readThemePref);
  const [resolved, setResolved] = useState<"light" | "dark">(() =>
    document.documentElement.classList.contains("dark") ? "dark" : "light",
  );
  useEffect(() => {
    try {
      localStorage.setItem(THEME_KEY, pref);
    } catch {
      // A browser that blocks storage keeps the theme for this visit only.
    }
    const m = window.matchMedia(DARK_QUERY);
    const apply = () => {
      const t = pref === "system" ? (m.matches ? "dark" : "light") : pref;
      paintTheme(t);
      setResolved(t);
    };
    apply();
    if (pref !== "system") return;
    m.addEventListener("change", apply);
    return () => m.removeEventListener("change", apply);
  }, [pref]);
  return [pref, setPref, resolved];
}

interface Notice {
  tone: "ok" | "error";
  text: string;
  problems?: string[];
  conflict?: boolean;
}

interface NavList {
  dir: "up" | "down";
  from: string;
  items: string[];
  active: number;
}

const OPTION_WORDS: Record<string, string> = {
  layout: "Layout",
  direction: "Flow direction",
  depth: "Highlight depth",
  "chain-contains": "Chain counts contains",
  "chain-shapes": "Chain counts shapes",
  "chain-changes": "Chain counts changes",
  "chain-blocked_by": "Chain counts blocked by",
  group: "Group by section",
  collapse: "Collapse",
  labels: "Names shown",
  show: "Show decisions",
};

export function App(): React.ReactElement {
  const [data, setData] = useState<PlanData | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [renderError, setRenderError] = useState<string | null>(null);
  const [diskChanged, setDiskChanged] = useState<string[] | null>(null);
  /** Each served md's hash as last read or written; a write sends its own file's. */
  const hashRef = useRef<Record<string, string> | null>(null);
  /** The md asked for: a served md's key, "both", or null for the server's first. */
  const viewRef = useRef<string | null>(readViewPref());
  /** A link into an md not on screen: shown once "Both" has loaded. */
  const pendingGoRef = useRef<{ src: string; local: string } | null>(null);
  const writingRef = useRef(false);
  const queueRef = useRef<Promise<unknown>>(Promise.resolve());
  /** Writes queued or running, by what they send. */
  const pendingRef = useRef(new Map<string, Promise<boolean>>());
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<Notice | null>(null);

  const [opts, setOpts] = useState<ViewOptions>(loadOptions);
  const layout = opts.layout;
  const [themePref, setThemePref] = useTheme();
  const narrow = useNarrow();
  /** Which way the flow runs: the options' switch, left to right unless turned. */
  const flowDir: FlowDir = opts.direction;
  /** The two arrow keys that follow the flow: up first, then down. */
  const keys = flowDir === "lr" ? (["←", "→"] as const) : (["↑", "↓"] as const);
  const upSide = flowDir === "lr" ? "left" : "above";
  const downSide = flowDir === "lr" ? "right" : "below";
  const vv = useVisualViewport();

  const [selected, setSelected] = useState<string | null>(null);
  const [pinned, setPinned] = useState<string | null>(null);
  const [panelFolded, setPanelFolded] = useState(false);
  const [fullText, setFullText] = useState<string | null>(null);
  const [preview, setPreview] = useState<{ id: string; option: string } | null>(null);
  const [navList, setNavList] = useState<NavList | null>(null);
  const [listOpen, setListOpen] = useState(false);
  const [announce, setAnnounce] = useState("");
  const [logged, setLogged] = useState<string | null>(null);
  const [phoneLink, setPhoneLink] = useState<PhoneLink | null>(null);
  const [phoneOpen, setPhoneOpen] = useState(false);
  const [, setCameraTick] = useState(0);
  const [thought, setThought] = useState("");
  /** A screenshot pasted or picked into the thought bar, saved when the thought is added. */
  const [thoughtPicture, setThoughtPicture] = useState<HeldPicture | null>(null);
  const [isPending, startTransition] = useTransition();
  const [pendingAt, setPendingAt] = useState<{ x: number; y: number } | null>(null);
  /** A picture a box links to, shown large over the page. */
  const [picture, setPicture] = useState<{ url: string; label: string } | null>(null);
  /** Each node's unsent words, by node id: they stay with their node through a switch, a resize or a pin. */
  const [drafts, setDrafts] = useState<ReadonlyMap<string, Draft>>(() => new Map());
  const editDraft = useCallback((id: string, change: Partial<Draft> | ((now: Draft) => Partial<Draft>)) => {
    setDrafts((m) => {
      const now = m.get(id) ?? EMPTY_DRAFT;
      const d = { ...now, ...(typeof change === "function" ? change(now) : change) };
      const next = new Map(m);
      if (d.text === "" && d.picture === null && d.build === null) next.delete(id);
      else next.set(id, d);
      return next;
    });
  }, []);
  /** Each Options row's open "Into Hylla" note, by option key; kept here because the panel unmounts on a phone. */
  const [optionNotes, setOptionNotes] = useState<ReadonlyMap<string, string>>(() => new Map());
  const editOptionNote = useCallback(
    (option: string, change: string | null | ((now: string | null) => string | null)) => {
      setOptionNotes((m) => {
        const note = typeof change === "function" ? change(m.get(option) ?? null) : change;
        const next = new Map(m);
        if (note === null) next.delete(option);
        else next.set(option, note);
        return next;
      });
    },
    [],
  );

  const canvasRef = useRef<CanvasHandle>(null);
  const regionRef = useRef<HTMLDivElement | null>(null);
  /**
   * The graph region's size, kept as state. Read from the DOM during render it
   * would be the size before this render's own changes (the side list coming
   * back, a notice growing the footer), so whatever is placed from it lands in
   * the old place until something else renders.
   */
  const [regionSize, setRegionSize] = useState<{ width: number; height: number } | null>(null);
  const regionCallback = useCallback((el: HTMLDivElement | null) => {
    regionRef.current = el;
    if (el === null) return;
    const ro = new ResizeObserver(() => {
      const next = { width: el.clientWidth, height: el.clientHeight };
      setRegionSize((s) => (s && s.width === next.width && s.height === next.height ? s : next));
    });
    ro.observe(el);
    return () => {
      ro.disconnect();
      regionRef.current = null;
    };
  }, []);
  const thoughtSendingRef = useRef(false);
  const listRef = useRef<HTMLUListElement>(null);
  const sheetRef = useRef<HTMLDivElement>(null);
  const frameRef = useRef<HTMLDivElement>(null);
  const legendRef = useRef<HTMLDivElement>(null);
  const panelFullRef = useRef<HTMLDetailsElement>(null);
  const optionsButtonRef = useRef<HTMLButtonElement>(null);
  const followRef = useRef(false);
  const thoughtId = useId();
  const jumpId = useId();
  const themeId = useId();
  const phoneId = useId();

  const load = useCallback(async () => {
    try {
      let d: PlanData;
      try {
        d = await fetchGraph(viewRef.current);
      } catch (err) {
        // A remembered md this server does not serve: show its first one.
        if (!(err instanceof ViewMissing)) throw err;
        viewRef.current = null;
        d = await fetchGraph(null);
      }
      viewRef.current = d.view;
      hashRef.current = { ...d.hashes };
      setData(d);
      setLoadError(null);
      setDiskChanged(null);
      // A refused write asked for this reload; once it is done the ask is stale.
      setNotice((n) => (n?.conflict ? null : n));
    } catch (err) {
      setLoadError(err instanceof Error ? err.message : String(err));
    }
  }, []);

  /** Shows one md, or "both"; the choice is remembered for this browser. */
  const switchView = useCallback(
    (view: string) => {
      viewRef.current = view;
      saveViewPref(view);
      void load();
    },
    [load],
  );

  useEffect(() => {
    void load();
  }, [load]);

  // The phone link exists only when the server runs with --lan or --tailnet,
  // and only the page on the Mac is given it.
  useEffect(() => {
    fetchPhoneLink()
      .then(setPhoneLink)
      .catch(() => setPhoneLink(null));
  }, []);

  // The md files are the database: an edit on disk shows a reload note naming the file.
  useEffect(() => {
    const timer = window.setInterval(() => {
      const known = hashRef.current;
      if (writingRef.current || known === null) return;
      fetchHashes()
        .then((now) => {
          if (writingRef.current) return;
          const changed = Object.keys(known).filter((k) => now[k] !== undefined && now[k] !== known[k]);
          if (changed.length > 0) setDiskChanged(changed);
        })
        .catch(() => setDiskChanged([]));
    }, POLL_MS);
    return () => window.clearInterval(timer);
  }, []);

  // ------------------------------------------------------------ the view the options make

  const derived = useMemo(
    () => (data ? deriveView(data, opts) : null),
    // Only these two options change which nodes and edges exist.
    // biome-ignore lint/correctness/useExhaustiveDependencies: see above
    [data, opts.show, opts.collapsed],
  );
  const view = derived?.data ?? null;
  const counted = useMemo(() => new Set<EdgeKind>(opts.chainKinds), [opts.chainKinds]);
  const limit = maxDepth(opts.depth);
  /** The layout's index: contains and shapes only, so a wait never sets a column. */
  const index = useMemo(() => (view ? buildIndex(view) : null), [view]);
  /** The chain's index: the kinds the options panel counts, among decisions unless `contains` is counted. */
  const chainIndex = useMemo(
    () => (view ? buildIndex(view, counted, !throughHubs(counted)) : null),
    [view, counted],
  );
  const byId = useMemo(() => new Map((view?.nodes ?? []).map((n) => [n.id, n])), [view]);
  const byIdAll = useMemo(() => new Map((data?.nodes ?? []).map((n) => [n.id, n])), [data]);
  const known = useMemo(() => new Set(byIdAll.keys()), [byIdAll]);
  const both = data?.view === BOTH;
  const sources = useMemo(() => data?.sources ?? [], [data]);
  const sourceLabel = useCallback(
    (src: string | null) => sources.find((s) => s.key === src)?.label ?? "",
    [sources],
  );
  /** Every node on screen by its md and its anchor there, for `#anchor` links inside that md. */
  const localKeys = useMemo(
    () => new Set((data?.nodes ?? []).map((n) => `${n.src}\u0000${n.local}`)),
    [data],
  );
  /** The md files on screen, by file name. */
  const shownFiles = useMemo(
    () =>
      data
        ? data.sources
            .filter((s) => data.view === BOTH || s.key === data.view)
            .map((s) => s.file)
            .join(" + ") || (data.md.split("/").pop() ?? "")
        : "",
    [data],
  );
  const palette = useMemo(() => (data ? planPalette(data) : new Map<string, string>()), [data]);
  const titleOf = useCallback(
    (id: string) => byIdAll.get(id)?.title ?? byId.get(id)?.title ?? id,
    [byId, byIdAll],
  );
  /** A node's Unblocks line as plain words, for a chain's header. */
  const unblocksOf = useCallback(
    (id: string) =>
      (byIdAll.get(id)?.unblocks ?? [])
        .map((l) => l.replace(/^\s*-\s+/, ""))
        .join(" ")
        .replace(/\[([^\]]+)\]\([^)\s]+\)/g, "$1")
        .replace(/\*\*|`/g, ""),
    [byIdAll],
  );
  const hasWaits = (view?.edges ?? []).some((e) => e.kind === "blocked_by");

  /** Where a node is on screen: itself, its collapsed section, or nowhere (filtered out). */
  const resolve = useCallback(
    (id: string): string | null =>
      derived?.alias.has(id) ? (derived.alias.get(id) ?? null) : byId.has(id) ? id : null,
    [derived, byId],
  );

  // A filter or a collapse can take the selected or pinned node off screen.
  useEffect(() => {
    if (!derived) return;
    const keep = (id: string | null) => (id === null ? null : resolve(id));
    setSelected(keep);
    setPinned(keep);
    setFullText(keep);
    setPreview((p) => (p && resolve(p.id) === p.id ? p : null));
  }, [derived, resolve]);

  /** The separate chains (Shapes among decisions), laid apart in both layouts. */
  const chains = useMemo(() => (view ? planChains(view) : null), [view]);

  /**
   * A node's chain. A section is a hub, so the chain among decisions leaves it
   * alone; clicked, it lights its own decisions instead, one step down (the
   * lines from a section to its decisions are not drawn between chains).
   */
  const chainFor = useCallback(
    (id: string): Chain | null => {
      if (!chainIndex || !view) return null;
      const c = chainOf(chainIndex, id, limit);
      const n = byId.get(id);
      if (!index || (n?.kind !== "group" && n?.kind !== "context") || c.up.size > 0 || c.down.size > 0) return c;
      // A read-first page or a section: what it holds and shapes, one step each way.
      const down = (index.down.get(id) ?? []).filter((k) => byId.has(k));
      const up = (index.up.get(id) ?? []).filter((k) => byId.has(k));
      if (down.length === 0 && up.length === 0) return c;
      return {
        focus: id,
        up: new Map(up.map((k) => [k, 1])),
        down: new Map(down.map((k) => [k, 1])),
        all: new Set([id, ...up, ...down]),
      };
    },
    [chainIndex, index, limit, byId],
  );

  const pinnedChain = useMemo(
    () => (pinned && byId.has(pinned) ? chainFor(pinned) : null),
    [chainFor, pinned, byId],
  );
  const visible = useMemo<ReadonlySet<string>>(
    () => pinnedChain?.all ?? new Set(byId.keys()),
    [pinnedChain, byId],
  );
  /**
   * The next boxes one step up or down: the first step of the node's own lit
   * chain, so the Up and Down buttons, the arrow keys and the chain counts
   * always agree (a step is part of the whole chain, never more than it).
   */
  const stepFrom = useCallback(
    (id: string, dir: "up" | "down"): string[] => {
      const c = index ? chainFor(id) : null;
      if (!c || !index) return [];
      const m = dir === "up" ? c.up : c.down;
      return byDistance(index, m).filter((k) => m.get(k) === 1 && visible.has(k));
    },
    [chainFor, index, visible],
  );
  const focusId = pinned ?? selected;
  const chain = useMemo(
    () => (focusId && byId.has(focusId) ? chainFor(focusId) : null),
    [chainFor, focusId, byId],
  );
  const previewTargets = useMemo<ReadonlySet<string>>(() => {
    if (!preview) return new Set();
    const n = byIdAll.get(preview.id);
    const raw = n?.options.find((o) => o.label === preview.option)?.changes ?? [];
    return new Set(raw.map(resolve).filter((x): x is string => x !== null && x !== preview.id));
  }, [preview, byIdAll, resolve]);

  // The graph's identity follows its STRUCTURE, so a comment or an answer
  // does not throw away the force layout. Grouping restarts it: the pull
  // towards a section is part of the layout.
  const drawKinds = useMemo(() => drawnKinds(counted), [counted]);
  // A section's line to each of its decisions would tie every chain to it and
  // pull them together; the knowledge graph leaves those out, as the flow does.
  const kgView = useMemo(
    () =>
      view && chains
        ? {
            ...view,
            edges: view.edges.filter(
              (e) => !(e.kind === "contains" && chains.hub.has(e.from) && !chains.hub.has(e.to)),
            ),
          }
        : null,
    [view, chains],
  );
  const structureKey = kgView
    ? `${opts.group}|${kgView.nodes.map((n) => `${n.id}:${n.title}`).join(",")}|${kgView.edges
        .filter((e) => drawKinds.has(e.kind))
        .map((e) => `${e.kind}:${e.from}>${e.to}`)
        .join(",")}`
    : "";
  // biome-ignore lint/correctness/useExhaustiveDependencies: keyed on structure on purpose
  const graph = useMemo(() => (kgView ? toGraphology(toView(kgView, drawKinds)) : null), [structureKey]);
  const hidden = useMemo<ReadonlySet<string>>(
    () => new Set([...byId.keys()].filter((id) => !visible.has(id))),
    [byId, visible],
  );
  const cosmosInput = useMemo(() => {
    if (!graph || !view) return null;
    for (const n of view.nodes) {
      if (graph.hasNode(n.id)) graph.setNodeAttribute(n.id, "kind", nodeKind(n));
    }
    return planCosmos(graph, hidden, chain, previewTargets, counted);
  }, [graph, view, hidden, chain, previewTargets, counted]);

  const sectionRank = useCallback(
    (id: string): number | null => {
      const n = byId.get(id);
      const sec = n ? sectionOf(n) : null;
      return sec === null ? null : (index?.order.get(sec) ?? null);
    },
    [byId, index],
  );
  const clusters = useMemo((): PlanClusters | null => {
    if (!cosmosInput || !chains) return null;
    if (!opts.group) {
      // Each separate chain pulls to a place of its own on a grid, the hubs of
      // each md to theirs, and every md keeps its own part of the space, so
      // unrelated chains sit apart and only the touches links cross files.
      const keys = sources.map((s) => s.key);
      const fileOf = (id: string) => Math.max(0, keys.indexOf(byIdAll.get(id)?.src ?? ""));
      const files = both ? keys.length : 1;
      const perFile: number[][] = Array.from({ length: files }, () => []);
      chains.chains.forEach((c, i) => perFile[both ? fileOf(c.members[0]) : 0].push(i));
      const hubCluster = (f: number) => chains.chains.length + f;
      const sizeOf = (cluster: number) =>
        cluster < chains.chains.length ? chains.chains[cluster].members.length : 1 + chains.hub.size / files;
      const positions: number[] = [];
      const disc = (cluster: number) => 2 * CHAIN_DISC * Math.sqrt(sizeOf(cluster)) + CHAIN_DISC;
      // Each md: rows of discs, each as wide as its chain is big (shelf
      // packing), the hub first, then the chains in their order (biggest
      // first), in a block about as wide as it is tall.
      const packed = perFile.map((list, f) => {
        const slots = [hubCluster(f), ...list];
        const width = Math.max(...slots.map(disc), Math.sqrt(slots.reduce((s, c) => s + disc(c) ** 2, 0)) * 1.2);
        const rows: { items: number[]; h: number; w: number }[] = [];
        let row = { items: [] as number[], h: 0, w: 0 };
        for (const cluster of slots) {
          const d = disc(cluster);
          if (row.items.length > 0 && row.w + d > width) {
            rows.push(row);
            row = { items: [], h: 0, w: 0 };
          }
          row.items.push(cluster);
          row.w += d;
          row.h = Math.max(row.h, d);
        }
        rows.push(row);
        return { rows, width, height: rows.reduce((s, r) => s + r.h, 0) };
      });
      // The files side by side, apart, the whole centred in the space.
      const fileGap = CHAIN_DISC * 8;
      const totalW = packed.reduce((s, p) => s + p.width, 0) + fileGap * (packed.length - 1);
      let left = (SPACE_SIZE - totalW) / 2;
      for (const p of packed) {
        let y = (SPACE_SIZE - p.height) / 2;
        for (const r of p.rows) {
          let x = left;
          for (const cluster of r.items) {
            const d = disc(cluster);
            positions[cluster * 2] = x + d / 2;
            positions[cluster * 2 + 1] = y + r.h / 2;
            x += d;
          }
          y += r.h;
        }
        left += p.width + fileGap;
      }
      return {
        ids: cosmosInput.indexToId.map((id) => {
          if (chains.hub.has(id)) return hubCluster(both ? fileOf(id) : 0);
          return chains.of.get(id);
        }),
        positions,
        strength: CHAIN_PULL,
      };
    }
    const ranks = [...new Set(cosmosInput.indexToId.map(sectionRank).filter((r): r is number => r !== null))].sort(
      (a, b) => a - b,
    );
    return {
      ids: cosmosInput.indexToId.map((id) => {
        const r = sectionRank(id);
        return r === null ? undefined : ranks.indexOf(r);
      }),
      positions: null,
    };
    // Read when the layout starts; the graph's identity already follows `group` and the ids.
    // biome-ignore lint/correctness/useExhaustiveDependencies: see above
  }, [graph, opts.group]);

  /** Links between the two files, drawn over the knowledge graph for the clicked node only. */
  const touchLinks = useMemo(
    () => (view?.edges ?? []).filter((e) => e.kind === "touches").map((e) => ({ from: e.from, to: e.to })),
    [view],
  );
  const named = useMemo<ReadonlySet<string>>(
    () => new Set([focusId].filter((x): x is string => x !== null)),
    [focusId],
  );
  // The chain, and the far end of each of the clicked node's links to the other file, win a name first.
  const favoured = useMemo<ReadonlySet<string>>(
    () =>
      new Set([
        ...(chain?.all ?? []),
        ...(focusId === null
          ? []
          : touchLinks.flatMap((e) => (e.from === focusId ? [e.to] : e.to === focusId ? [e.from] : []))),
      ]),
    [chain, focusId, touchLinks],
  );
  const labelAllow = useMemo<ReadonlySet<string> | null>(() => {
    if (opts.labels === "all") return null;
    if (chain) return chain.all;
    return new Set((view?.nodes ?? []).filter((n) => n.kind === "group").map((n) => n.id));
  }, [opts.labels, chain, view]);

  const flow = useMemo(() => {
    if (!index || !chains || !view) return null;
    const isSection = (id: string) => byId.get(id)?.kind === "group";
    const rank = opts.group ? sectionRank : null;
    // The space between two files holds one track per node with a link across, apart from every other.
    const crossing = new Set(view.edges.filter((e) => e.kind === "touches").map((e) => e.from)).size;
    const gap = Math.max(AREA_GAP, crossing * 12 + 60);
    try {
      return {
        // Every md at once: each laid out alone, then placed apart (flowLayoutParts).
        layout: both
          ? flowLayoutParts(
              index,
              visible,
              (id) => byId.get(id)?.src ?? "",
              sources.map((s) => s.key),
              isSection,
              rank,
              flowDir,
              chains,
              gap,
            )
          : flowLayoutChains(index, visible, chains, isSection, rank, flowDir),
        error: null,
      };
    } catch (err) {
      if (err instanceof FlowCycleError) return { layout: null, error: err.message };
      throw err;
    }
  }, [index, visible, byId, opts.group, sectionRank, flowDir, both, sources, chains, view]);

  /**
   * What the flow's `Fit` frames: the clicked or pinned chain, else the start
   * of the flow (the read-first pages and sections of the first file shown).
   * `Whole file` beside it shows everything.
   */
  const fitTarget = useMemo(() => {
    if (chain) return { ids: [...chain.all], label: "chain" };
    const first = sources[0]?.key;
    const start = [...(chains?.hub ?? [])].filter((id) => byId.has(id) && (!both || byId.get(id)?.src === first));
    return { ids: start, label: "start" };
  }, [chain, chains, byId, both, sources]);

  const boxOpen = !navList && !pinned && selected !== null && fullText !== selected;
  /** The box is a bottom sheet: on a phone, and wherever docking it would leave too little graph beside it. */
  const asSheet = narrow || (regionSize !== null && regionSize.width - BOX_W - 16 < DOCK_MIN_FREE);

  /** What covers the canvas right now, so framing and revealing avoid it. */
  const coveredBy = useCallback((): Insets => {
    const legend = legendRef.current?.offsetHeight ?? 0;
    const top = legend > 0 ? legend + 16 : 0;
    if (asSheet) return { top, bottom: sheetRef.current?.offsetHeight ?? 0 };
    if (boxOpen || preview) return { top, right: BOX_W + 16 };
    return { top };
  }, [asSheet, preview, boxOpen]);

  // The docked box and the sheet are one element under one key, moved, so a
  // switch between them keeps typing and focus but also a scroll that meant
  // something only in the other shape. The focused field is brought into view;
  // with nothing focused in the box, it opens at its title.
  useLayoutEffect(() => {
    const el = asSheet ? sheetRef.current : frameRef.current;
    if (el === null) return;
    const a = document.activeElement;
    if (!(a instanceof HTMLElement) || !el.contains(a)) {
      el.scrollTop = 0;
      return;
    }
    // By hand, not scrollIntoView: that would also scroll the graph region
    // (overflow hidden, yet scrollable from script) and shift the canvas.
    const box = el.getBoundingClientRect();
    const r = a.getBoundingClientRect();
    if (r.bottom > box.bottom) el.scrollTop += r.bottom - box.bottom + 8;
    else if (r.top < box.top) el.scrollTop -= box.top - r.top + 8;
  }, [asSheet]);

  // ------------------------------------------------------------ actions

  const say = useCallback(
    (id: string) => {
      const c = chainFor(id);
      if (!c || !view || !index) return;
      let line = `${titleOf(id)}. ${c.up.size} up, ${c.down.size} down.`;
      if (hasWaits) {
        const w = waitsOf(view, index.order, id);
        line += ` Waits on ${w.on.length}. ${w.by.length} ${w.by.length === 1 ? "waits" : "wait"} on it.`;
      }
      setAnnounce(line);
    },
    [chainFor, view, index, titleOf, hasWaits],
  );

  const pin = useCallback(
    (id: string) => {
      setPinned(id);
      setSelected(id);
      setFullText(null);
      setPreview(null);
      setNavList(null);
      setPanelFolded(false);
      say(id);
      // The button that pinned may unmount with the box; keep the keys working.
      regionRef.current?.focus({ preventScroll: true });
    },
    [say],
  );

  const select = useCallback(
    (id: string) => {
      if (pinned) {
        if (visible.has(id)) pin(id);
        return;
      }
      setSelected(id);
      setPreview((p) => (p && p.id === id ? p : null));
      setNavList(null);
      setFullText((f) => (f ? id : f));
      say(id);
    },
    [pinned, visible, pin, say],
  );

  const goTo = useCallback(
    (raw: string) => {
      const id = resolve(raw);
      if (id === null) {
        const text = `${titleOf(raw)} is hidden by "Show decisions" in the options.`;
        setAnnounce(text);
        setNotice({ tone: "ok", text });
        return;
      }
      // Leaving a pinned chain drops the pin and the full text open beside it;
      // otherwise an open full text follows to the new node, as a click does.
      if (pinned && !visible.has(id)) {
        setPinned(null);
        setFullText(null);
      } else if (!pinned) setFullText((f) => (f ? id : f));
      setSelected(id);
      setPreview(null);
      setNavList(null);
      setListOpen(false);
      say(id);
      window.requestAnimationFrame(() => canvasRef.current?.reveal(id, coveredBy()));
    },
    [resolve, titleOf, pinned, visible, say, coveredBy],
  );

  /** Goes to an anchor in one md: here if that md is shown, else after switching to "Both". */
  const goLocal = useCallback(
    (src: string, local: string) => {
      if (!data) return;
      if (data.view === BOTH) {
        goTo(`${src}:${local}`);
        return;
      }
      if (data.view === src || data.sources.length <= 1) {
        goTo(local);
        return;
      }
      pendingGoRef.current = { src, local };
      setAnnounce(`Showing both files, to reach ${local}.`);
      switchView(BOTH);
    },
    [data, goTo, switchView],
  );

  // A link followed into an md that was not on screen lands once "Both" has drawn.
  useEffect(() => {
    const p = pendingGoRef.current;
    if (!p || !data || data.view !== BOTH || !derived) return;
    pendingGoRef.current = null;
    goTo(`${p.src}:${p.local}`);
  }, [data, derived, goTo]);

  /**
   * What a box's links reach, from that box's own md: `#anchor` in the same
   * md, `FILE.md#anchor` in another served md, or a node already on screen
   * (its chain, its waits).
   */
  const linkFor = useCallback(
    (n: PlanNode): { known: Known; onGo: (target: string) => void } => {
      const split = (t: string) => {
        const i = t.indexOf("#");
        return { file: t.slice(0, i), anchor: t.slice(i + 1) };
      };
      return {
        known: {
          has: (t: string) =>
            FILE_LINK.test(t)
              ? sources.some((s) => s.file === split(t).file)
              : localKeys.has(`${n.src}\u0000${t}`) || (both && byIdAll.has(t)),
          // A picture the box links to, served from beside its own md.
          asset: (path: string) =>
            IMAGE_PATH.test(path) && !path.startsWith("/")
              ? `/api/file?src=${encodeURIComponent(n.src)}&path=${encodeURIComponent(path)}`
              : null,
          openImage: (url: string, label: string) => setPicture({ url, label }),
        },
        onGo: (t: string) => {
          if (FILE_LINK.test(t)) {
            const { file, anchor } = split(t);
            const far = sources.find((s) => s.file === file);
            if (far) goLocal(far.key, anchor);
            return;
          }
          if (both && byIdAll.has(t)) {
            goTo(t);
            return;
          }
          goLocal(n.src, t);
        },
      };
    },
    [sources, localKeys, both, byIdAll, goLocal, goTo],
  );

  /**
   * First click: the box and the lit chain. Second click on the same node: pin.
   * In a pinned chain a click on another node pins that one. The work runs as
   * a transition, so the mark at the pointer paints first and stays until the
   * new picture is ready.
   */
  const onNodeClick = useCallback(
    (id: string, at: { x: number; y: number }) => {
      regionRef.current?.focus({ preventScroll: true });
      setPendingAt(at);
      startTransition(() => {
        if (pinned) {
          if (id !== pinned && visible.has(id)) pin(id);
          return;
        }
        if (selected === id) pin(id);
        else select(id);
      });
    },
    [pinned, selected, visible, pin, select],
  );

  const onBackgroundClick = useCallback(() => {
    setNavList(null);
    if (pinned) return;
    // The same words Escape says, so a screen reader hears the box go.
    if (selected !== null) setAnnounce("Nothing selected.");
    setSelected(null);
    setPreview(null);
  }, [pinned, selected]);

  const onCamera = useCallback(() => {
    if (followRef.current) setCameraTick((t) => t + 1);
  }, []);

  // The phone's list unmounts with whatever had focus in it; focus goes back to the button that opened it.
  const closeList = useCallback(() => {
    setListOpen(false);
    window.requestAnimationFrame(() => optionsButtonRef.current?.focus());
  }, []);

  const stepBack = useCallback(() => {
    if (picture) return setPicture(null);
    if (phoneOpen) return setPhoneOpen(false);
    if (listOpen) return closeList();
    if (navList) {
      setNavList(null);
      regionRef.current?.focus({ preventScroll: true });
      return;
    }
    if (preview) return setPreview(null);
    if (fullText) return setFullText(null);
    if (pinned) {
      setPinned(null);
      setAnnounce("Unpinned. The whole plan shows again.");
      regionRef.current?.focus({ preventScroll: true });
      return;
    }
    if (selected) {
      setSelected(null);
      setAnnounce("Nothing selected.");
    }
  }, [picture, phoneOpen, listOpen, closeList, navList, preview, fullText, pinned, selected]);

  const togglePin = useCallback(() => {
    if (!selected) return;
    if (pinned === selected) {
      setPinned(null);
      setAnnounce("Unpinned.");
    } else pin(selected);
  }, [selected, pinned, pin]);

  const move = useCallback(
    (dir: "up" | "down") => {
      if (!index) return;
      const from = focusId;
      if (!from) {
        if (index.root) goTo(index.root);
        return;
      }
      const items = stepFrom(from, dir);
      if (items.length === 0) {
        setAnnounce(`Nothing ${dir} from ${titleOf(from)}.`);
        return;
      }
      if (items.length === 1) {
        if (pinned) pin(items[0]);
        else goTo(items[0]);
        window.requestAnimationFrame(() => canvasRef.current?.reveal(items[0], coveredBy()));
        return;
      }
      setNavList({ dir, from, items, active: 0 });
      setAnnounce(`${items.length} ${dir}. Use up and down arrows, then Enter.`);
    },
    [index, focusId, stepFrom, pinned, pin, goTo, titleOf, coveredBy],
  );

  const pick = useCallback(
    (id: string) => {
      setNavList(null);
      if (pinned) pin(id);
      else goTo(id);
      regionRef.current?.focus({ preventScroll: true });
      window.requestAnimationFrame(() => canvasRef.current?.reveal(id, coveredBy()));
    },
    [pinned, pin, goTo, coveredBy],
  );

  useEffect(() => {
    if (navList) listRef.current?.focus({ preventScroll: true });
  }, [navList]);

  // The full text opened beside a pinned box can sit below the fold of the panel.
  const fullBesidePin = pinned !== null && fullText === pinned;
  useEffect(() => {
    if (fullBesidePin) panelFullRef.current?.scrollIntoView({ block: "nearest" });
  }, [fullBesidePin]);

  // Pinning filters the view to the chain, and the chain then fills what is
  // left of the canvas, in both layouts. Runs after the top panel has taken
  // its height, before the browser paints.
  // coveredBy is read, not watched: a pin changes the frame, a sheet opening
  // or closing does not. Keyed on the chain's members, not the chain object:
  // a write reads the file back and builds a new one, and must not reframe.
  const pinnedKey = pinnedChain ? [...pinnedChain.all].sort().join(",") : "";
  // biome-ignore lint/correctness/useExhaustiveDependencies: see above
  useLayoutEffect(() => {
    if (layout === "graph") canvasRef.current?.fit(pinnedChain ? [...pinnedChain.all] : null, coveredBy());
    else if (pinnedChain) canvasRef.current?.fit(null, coveredBy());
  }, [pinnedKey, layout, panelFolded]);

  // A click: the node and its immediate neighbours stay in the part the box
  // (docked right, or a sheet on a phone) leaves free. A layout switch draws a
  // new canvas, which frames its start; the selected node is framed again
  // after it, so the box never names a node the view has lost.
  // biome-ignore lint/correctness/useExhaustiveDependencies: on selection and layout only
  useLayoutEffect(() => {
    if (!selected || pinned || !index) return;
    const near = [selected, ...stepFrom(selected, "up"), ...stepFrom(selected, "down")];
    canvasRef.current?.fitNear(near, coveredBy());
  }, [selected, pinned, layout]);

  // A resize (a window dragged, a phone turned, the side list folding into a
  // sheet) keeps the user's place: a pinned chain is framed again to fill the
  // view, and a clicked node and its neighbours stay in the part the box or
  // sheet leaves free. fitNear moves nothing when they already show there.
  // A change of height alone (a notice under a write, a phone keyboard) moves
  // nothing, so it never undoes a pan or zoom the user chose.
  // With nothing clicked, the start picture is framed again for the new shape,
  // or, after a pan or zoom, the same middle stays in the middle.
  const lastSizeRef = useRef<{ width: number; height: number } | null>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: on a size change only
  useLayoutEffect(() => {
    if (regionSize === null || !index) return;
    const last = lastSizeRef.current;
    lastSizeRef.current = regionSize;
    if (last === null || last.width === regionSize.width) return;
    if (pinnedChain) {
      canvasRef.current?.fit(layout === "graph" ? [...pinnedChain.all] : null, coveredBy());
      return;
    }
    if (!selected) {
      canvasRef.current?.keepPlace?.(
        { dx: (regionSize.width - last.width) / 2, dy: (regionSize.height - last.height) / 2 },
        coveredBy(),
      );
      return;
    }
    const near = [selected, ...stepFrom(selected, "up"), ...stepFrom(selected, "down")];
    canvasRef.current?.fitNear(near, coveredBy());
  }, [regionSize]);

  // A previewed option frames its node and every decision it would change, in
  // the part of the canvas the box and the legend leave free.
  useLayoutEffect(() => {
    if (!preview || previewTargets.size === 0) return;
    canvasRef.current?.fit([preview.id, ...previewTargets], coveredBy());
  }, [preview, previewTargets, coveredBy]);

  // Test seams: a canvas point has no DOM element, so a browser driver asks
  // where a node is drawn before it moves the pointer there.
  useEffect(() => {
    const w = window as unknown as Record<string, unknown>;
    w.__planviewPos = (id: string) => {
      const p = canvasRef.current?.screenPos(id);
      const r = regionRef.current?.getBoundingClientRect();
      return p && r ? { x: r.left + p.x, y: r.top + p.y } : null;
    };
    w.__planviewFit = (ids: string[] | null) => canvasRef.current?.fit(ids, {});
    w.__planviewRect = (id: string) => {
      const p = canvasRef.current?.screenRect(id);
      const r = regionRef.current?.getBoundingClientRect();
      return p && r ? { x: r.left + p.x, y: r.top + p.y, w: p.w, h: p.h } : null;
    };
  }, []);
  useEffect(() => {
    const l = flow?.layout;
    (window as unknown as Record<string, unknown>).__planviewFlow = l
      ? {
          crossings: l.crossings,
          crossingsFree: l.crossingsFree,
          crossingsKept: l.crossingsKept,
          sectionsInFileOrder: l.sectionsInFileOrder,
          waypoints: l.waypoints,
          columns: l.columns,
        }
      : null;
  }, [flow]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement | null;
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      // Esc steps back from anywhere but a place that takes typing: a radio,
      // a checkbox or a closed select has no use for it, and a keyboard user
      // there must not have to Tab back to the graph first.
      if (e.key === "Escape") {
        const typing =
          t?.closest("textarea, [contenteditable='true'], [role='listbox']") ||
          (t instanceof HTMLInputElement && !["radio", "checkbox", "button", "submit", "reset", "range", "color", "file"].includes(t.type));
        if (!typing) stepBack();
        return;
      }
      if (t?.closest("input, textarea, select, [contenteditable='true'], [role='listbox']")) return;
      const inRegion = t === document.body || (t !== null && regionRef.current?.contains(t));
      if (e.key === "p" || e.key === "P") {
        e.preventDefault();
        togglePin();
        return;
      }
      // Enter on the graph is the second click: pin what is selected.
      if (e.key === "Enter" && inRegion && t === regionRef.current) {
        e.preventDefault();
        if (selected && !pinned) pin(selected);
        return;
      }
      // The arrows follow the flow (DL-470 item 3): ← → left to right, ↑ ↓ top to bottom (DL-472).
      const [upKey, downKey] = flowDir === "lr" ? ["ArrowLeft", "ArrowRight"] : ["ArrowUp", "ArrowDown"];
      if (e.key === upKey || e.key === downKey) {
        if (!inRegion) return;
        e.preventDefault();
        move(e.key === upKey ? "up" : "down");
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [stepBack, togglePin, move, selected, pinned, pin, flowDir]);

  // ------------------------------------------------------------ writes

  /**
   * One write at a time, each with the hash the last one returned for its
   * file, so quick switches in the options panel never refuse each other.
   * `src` is the md the write goes into: the node's own file. `reload` reads
   * the files back (a comment or a choice shows in the box); the end sections
   * change nothing on screen, so they only take the new hash.
   */
  const write = useCallback(
    (
      path: WritePath,
      body: Record<string, string | undefined>,
      done: string | null,
      reload: boolean,
      src: string,
    ): Promise<boolean> => {
      const run = async (): Promise<boolean> => {
        const hash = hashRef.current?.[src];
        if (hash === undefined) {
          setNotice({ tone: "error", text: `No file is loaded for “${src}”. Reload the page. Nothing was written.` });
          return false;
        }
        writingRef.current = true;
        setBusy(true);
        try {
          // An older server serves one md and takes no `src`: it is left out there.
          const h = await postWrite(path, { ...body, src: src || undefined, hash });
          hashRef.current = { ...hashRef.current, [src]: h };
          if (reload) await load();
          if (done !== null) setNotice({ tone: "ok", text: done });
          return true;
        } catch (err) {
          if (err instanceof WriteError) {
            setNotice({
              tone: "error",
              text: err.message,
              problems: err.problems,
              conflict: err.status === 409,
            });
          } else {
            setNotice({ tone: "error", text: String(err) });
          }
          return false;
        } finally {
          writingRef.current = false;
          setBusy(false);
        }
      };
      // A choice or a "This should be in Hylla" line sent again while the same
      // one is still pending is a double click, not a second answer: it is
      // not sent twice. The use log is left out: on, off, on is three lines.
      const key = path === "/api/use" ? null : `${src}\u0000${path}\u0000${JSON.stringify(body)}`;
      const same = key === null ? undefined : pendingRef.current.get(key);
      if (same !== undefined) return same;
      const next = queueRef.current.then(run, run);
      queueRef.current = next;
      if (key !== null) {
        pendingRef.current.set(key, next);
        void next.finally(() => pendingRef.current.delete(key));
      }
      return next;
    },
    [load],
  );

  /**
   * Where a write that belongs to no node goes (a thought, a use-log line):
   * the md of the node in focus, else the md shown, else the first md.
   */
  const defaultSrc = useCallback((): string => {
    const f = focusId ? byIdAll.get(focusId) : undefined;
    if (f) return f.src;
    if (data && data.view !== BOTH) return data.view;
    return data?.sources[0]?.key ?? "";
  }, [focusId, byIdAll, data]);
  const fileOfSrc = useCallback(
    (src: string) => sources.find((s) => s.key === src)?.file || shownFiles,
    [sources, shownFiles],
  );

  const changeOption = useCallback(
    (next: ViewOptions, change: OptionChange) => {
      setOpts(next);
      saveOptions(next);
      const words = `${OPTION_WORDS[change.option] ?? change.option}${change.item ? ` ${titleOf(change.item).split(" · ")[0]}` : ""}: ${change.value}`;
      // The line goes into the md of the section it names, else of the node in focus.
      const item = change.item ? byIdAll.get(change.item) : undefined;
      const focus = focusId ? byIdAll.get(focusId) : undefined;
      const src = item?.src ?? defaultSrc();
      void write(
        "/api/use",
        {
          option: change.option,
          value: change.value,
          from: change.from,
          item: item?.local ?? change.item,
          focus: focus && focus.src === src ? focus.local : undefined,
        },
        null,
        false,
        src,
      ).then((ok) => {
        if (ok) setLogged(`Logged in ${fileOfSrc(src)}: ${words}.`);
      });
    },
    [write, titleOf, focusId, byIdAll, defaultSrc, fileOfSrc],
  );

  /** Saves a held picture beside the md `src`; its path, or null with the reason shown. */
  const savePicture = useCallback(async (src: string, pic: HeldPicture): Promise<string | null> => {
    try {
      return await postPicture(src, pic);
    } catch (err) {
      setNotice({ tone: "error", text: err instanceof Error ? err.message : String(err) });
      return null;
    }
  }, []);
  const refusePicture = useCallback((why: string) => setNotice({ tone: "error", text: why }), []);

  const buildOption = useCallback(
    (option: string, value: string | undefined, note: string) => {
      const src = defaultSrc();
      return write(
        "/api/build",
        { option, value, note },
        `Written under “Build into Hylla” in ${fileOfSrc(src)}: ${OPTION_WORDS[option] ?? "which edge kinds the chain counts"}.`,
        false,
        src,
      );
    },
    [write, defaultSrc, fileOfSrc],
  );

  // ------------------------------------------------------------ render

  const rootStyle: React.CSSProperties =
    vv.height === null ? {} : { height: vv.height, transform: `translateY(${vv.top}px)` };

  if (loadError && !data) {
    return (
      <main className="flex h-full items-center justify-center p-6">
        <Alert variant="destructive" data-tone="error" className="max-w-lg">
          <AlertTitle>The plan did not load</AlertTitle>
          <AlertDescription>{loadError}</AlertDescription>
        </Alert>
      </main>
    );
  }
  if (!data || !view || !derived || !index || !chainIndex || !graph || !cosmosInput || !flow) {
    return (
      <main className="flex h-full items-center justify-center" role="status">
        Loading the plan…
      </main>
    );
  }

  const boxId = boxOpen ? selected : null;
  followRef.current = navList !== null;
  const region = regionSize;
  /** The arrow list opens on the side of the node it leads to: up (before it) or down (after it) in the flow. */
  const place = (id: string, dir: "up" | "down", w: number) => {
    const p = canvasRef.current?.screenPos(id);
    if (!p || !region) return null;
    if (layout === "flow" && flowDir === "tb") {
      const left = Math.max(8, Math.min(p.x - w / 2, region.width - w - 8));
      const top = dir === "up" ? Math.max(8, p.y - 40 - 300) : Math.min(p.y + 30, region.height - 220);
      return { left, top, maxHeight: region.height - top - ZOOM_BAR_H };
    }
    let left = dir === "up" ? p.x - p.r - 14 - w : p.x + p.r + 14;
    left = Math.max(8, Math.min(left, region.width - w - 8));
    const top = Math.max(8, Math.min(p.y - 48, region.height - 220));
    return { left, top, maxHeight: region.height - top - ZOOM_BAR_H };
  };
  // The box docks to the right edge, and a click frames the node and its
  // neighbours in what is left, so the box never covers them. It is placed by
  // CSS against the region itself, so it follows every change of the region's
  // size in the same frame; a size read in render would lag one render behind.
  const boxPlace =
    boxId === null || asSheet ? null : { right: 8, top: 8, maxHeight: `calc(100% - ${8 + ZOOM_BAR_H}px)` };
  const listPlace = navList ? place(navList.from, navList.dir, Math.min(300, (region?.width ?? 300) - 16)) : null;

  const boxNode = boxId ? byId.get(boxId) : undefined;
  const boxChain = boxId ? chainFor(boxId) : null;
  const panelId = pinned ?? fullText;
  const panelNode = panelId ? byId.get(panelId) : undefined;
  const panelChain = panelId ? chainFor(panelId) : null;
  const waitsFor = (id: string) => (hasWaits ? waitsOf(view, index.order, id) : null);

  // Every write from a box goes into that node's own md, under its own anchor.
  const boxProps = (id: string) => {
    const n = byIdAll.get(id) ?? byId.get(id);
    const src = n?.src ?? "";
    const local = n?.local ?? id;
    const file = n?.file || shownFiles;
    const link = n ? linkFor(n) : { known, onGo: goTo };
    return {
    preview: preview?.id === id ? preview.option : null,
    busy,
    known: link.known,
    titleOf,
    sourceLabel,
    onGo: link.onGo,
    waits: waitsFor(id),
    onPreview: (label: string | null) => setPreview(label ? { id, option: label } : null),
    onChoose: (label: string) =>
      void write(
        "/api/choose",
        { id: local, option: label },
        label === "ok"
          ? `Wrote “ok” for ${titleOf(id)} in YOUR ANSWERS of ${file}.`
          : `Wrote option ${label} for ${titleOf(id)} in YOUR ANSWERS of ${file}.`,
        true,
        src,
      ),
    onComment: (text: string) =>
      write("/api/comment", { id: local, text }, `Comment added under ${titleOf(id)} in ${file}.`, true, src),
    onBuild: (note: string) =>
      write(
        "/api/build",
        { item: local, layout, note },
        `Written under “Build into Hylla” in ${file}: ${titleOf(id).split(" · ")[0]}.`,
        false,
        src,
      ),
    onPin: () => pin(id),
    onUnpin: () => {
      setPinned(null);
      setAnnounce("Unpinned.");
      regionRef.current?.focus({ preventScroll: true });
    },
    // Pinned, the full text opens beside the box in the same panel and the pin
    // stays, so Esc steps back full text, then the pin, then the selection.
    onFullText: () => {
      if (pinned !== id) setSelected(id);
      setFullText((f) => (f === id ? null : id));
    },
    fullTextOpen: fullBesidePin && pinned === id,
    onClose: () => {
      setSelected(null);
      setPreview(null);
    },
    draft: drafts.get(id) ?? EMPTY_DRAFT,
    onDraft: (change: Partial<Draft> | ((now: Draft) => Partial<Draft>)) => editDraft(id, change),
    nav: {
      keys: keys,
      up: stepFrom(id, "up").length,
      down: stepFrom(id, "down").length,
      onUp: () => move("up"),
      onDown: () => move("down"),
    },
    shapes: view.edges.filter((e) => e.kind === "shapes" && e.from === id).map((e) => e.to),
    onPicture: (pic: HeldPicture) => savePicture(src, pic),
    onRefuse: refusePicture,
    };
  };

  const legend = [...palette.entries()];
  const groups = view.nodes.filter((n) => n.kind === "group");
  const readFirst = view.nodes.filter((n) => n.kind === "context");
  const sections = (data.nodes ?? []).filter((n) => n.kind === "group" && n.local.startsWith("sec-"));
  /** With every md shown, which file a name belongs to. */
  const fromFile = (n: PlanNode) => (both ? `${sourceLabel(n.src)} · ` : "");
  const focusWaits = chain ? waitsFor(chain.focus) : null;
  const panelLink = panelNode ? linkFor(panelNode) : { known, onGo: goTo };
  const thoughtSrc = defaultSrc();
  const cannotAddThought = busy || (thought.trim() === "" && thoughtPicture === null);
  const touchCount = view.edges.filter((e) => e.kind === "touches").length;
  /** Open calls only you can make: the same count the md gives, one per "Needs you" badge. */
  const needCount = data.nodes.filter((n) => n.needsYou).length;

  const sideList = (
    <>
      <div className="flex flex-col gap-1">
        <label htmlFor={jumpId} className="text-xs font-medium text-muted-foreground">
          Jump to
        </label>
        <select
          id={jumpId}
          className="h-10 rounded-3xl border border-muted-foreground/50 bg-background px-3 text-sm focus-visible:outline-2 focus-visible:outline-ring"
          value={focusId ?? ""}
          onChange={(e) => {
            if (e.target.value) goTo(e.target.value);
          }}
        >
          <option value="">Choose a node…</option>
          {readFirst.length > 0 && (
            <optgroup label="Read first">
              {readFirst.map((n) => (
                <option key={n.id} value={n.id}>
                  {fromFile(n)}
                  {n.title}
                </option>
              ))}
            </optgroup>
          )}
          {groups.map((g) => (
            <optgroup key={g.id} label={`${fromFile(g)}${g.title}`}>
              <option value={g.id}>{g.title}</option>
              {view.nodes
                .filter((n) => n.parent === g.id && n.kind === "decision")
                .map((n) => (
                  <option key={n.id} value={n.id}>
                    {n.title}
                  </option>
                ))}
            </optgroup>
          ))}
        </select>
      </div>

      <OptionsPanel
        opts={opts}
        sections={sections.map((s) => ({ id: s.id, title: `${fromFile(s)}${s.title}` }))}
        folded={derived.folded}
        loopsDropped={derived.loopsDropped}
        busy={busy}
        logged={logged}
        onChange={changeOption}
        onBuild={buildOption}
        notes={optionNotes}
        onNote={editOptionNote}
      />

      <section aria-labelledby="chain-list-heading" className="flex flex-col gap-2">
        <h2 id="chain-list-heading" className="font-semibold">
          {chain ? `Chain of ${titleOf(chain.focus)}` : "Chain"}
        </h2>
        {!chain ? (
          <p className="text-muted-foreground">
            Click a node, or focus the graph and press <Kbd>{keys[1]}</Kbd>.
          </p>
        ) : (
          <>
            {opts.depth !== "all" && (
              <p className="text-xs text-muted-foreground">
                Up to {opts.depth} {opts.depth === "1" ? "step" : "steps"} each way (Highlight depth).
              </p>
            )}
            {(["up", "down"] as const).map((dir) => {
              const ids = byDistance(index, dir === "up" ? chain.up : chain.down);
              const dist = dir === "up" ? chain.up : chain.down;
              return (
                <div key={dir}>
                  <h3 className="text-xs font-medium text-muted-foreground">
                    {dir === "up" ? `Up (${upSide})` : `Down (${downSide})`}: {ids.length}
                  </h3>
                  {ids.length === 0 ? (
                    <p className="text-muted-foreground">None.</p>
                  ) : (
                    <ul className="flex flex-col">
                      {ids.map((id) => (
                        <li key={id}>
                          <button
                            type="button"
                            className="w-full rounded-lg px-2 py-1.5 text-left leading-snug hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring"
                            onClick={() => (pinned ? pin(id) : goTo(id))}
                          >
                            <span className="text-muted-foreground">{dist.get(id)} · </span>
                            {titleOf(id)}
                          </button>
                        </li>
                      ))}
                    </ul>
                  )}
                </div>
              );
            })}
            {focusWaits && (
              <div data-testid="chain-waits">
                <h3 className="text-xs font-medium text-muted-foreground">Waits (not in the chain)</h3>
                {(
                  [
                    ["Waits on", focusWaits.on],
                    ["Waited on by", focusWaits.by],
                  ] as const
                ).map(([label, ids]) => (
                  <div key={label} role="group" aria-label={`${label} ${ids.length}`}>
                    <p className="font-medium">
                      {label}: {ids.length === 0 ? <span className="font-normal text-muted-foreground">none</span> : ids.length}
                    </p>
                    {ids.length > 0 && (
                      <ul className="flex flex-col">
                        {ids.map((id) => (
                          <li key={id}>
                            <button
                              type="button"
                              className="w-full rounded-lg px-2 py-1.5 text-left leading-snug hover:bg-muted focus-visible:outline-2 focus-visible:outline-ring"
                              onClick={() => goTo(id)}
                            >
                              {titleOf(id)}
                            </button>
                          </li>
                        ))}
                      </ul>
                    )}
                  </div>
                ))}
              </div>
            )}
          </>
        )}
      </section>

      <section aria-labelledby="legend-heading" className="flex flex-col gap-1">
        <h2 id="legend-heading" className="font-semibold">
          Key
        </h2>
        {legend.map(([kind, color]) => (
          <p key={kind} className="flex items-center gap-2">
            <span aria-hidden="true" className="inline-block size-3 rounded-full" style={{ backgroundColor: color }} />
            {kind}
            {kind === "needs you" && <span className="text-muted-foreground">(● in Flow)</span>}
            {kind === "answered" && <span className="text-muted-foreground">(✓ in Flow)</span>}
          </p>
        ))}
        <p>
          <span className="font-semibold text-chain">Lit</span> = the paths through the clicked node, up and down, over the kinds the options count. The rest is dimmed.
        </p>
        <p>
          {throughHubs(counted)
            ? "The chain walks through sections and context items too (contains is counted)."
            : "The chain stays among decisions: sections and context items are left out of it."}
        </p>
        <p>
          <span className="font-semibold">Double outline, “Read first”</span> = context, never a choice. Read 1, then 2.
        </p>
        <p>
          <span className="font-semibold">Thick line</span> = the reading path: the whole picture → the 4/4 → each section.
        </p>
        <p>Solid arrow = Shapes. Dashed = a section holds it.</p>
        <p className="text-muted-foreground">
          No line runs from a read-first page or a section to a decision: it would cross other boxes. Click the page or
          section, and what it leads to lights up.
        </p>
        {counted.has("changes") && <p>Dash-dot = an option there changes it (counted in the options).</p>}
        <p>
          <span className="font-semibold text-wait">Dotted amber</span> = blocked by: a wait, not a dependency. It never sets a column.
          {!hasWaits && <span className="text-muted-foreground"> None in this file.</span>}
        </p>
        <p>
          <span className="font-semibold text-preview">Dashed purple</span> = an option you are previewing would change it.
        </p>
        {both && (
          <p data-testid="legend-touches">
            <span className="font-semibold text-touch">Teal line</span> = the only link between the files: the same
            question in both ({touchCount}). Answer once. Each file is laid out on its own, in its own frame.
            {layout === "graph" && " In the knowledge graph a teal ring marks a node with such a link; click it to draw its links, routed round the dots and names."}
          </p>
        )}
      </section>

      <section aria-labelledby="keys-heading" className="flex flex-col gap-1">
        <h2 id="keys-heading" className="font-semibold">
          Keys
        </h2>
        <p>Click a node: its box and chain. Click it again: pin.</p>
        <p>
          <Kbd>{keys[0]}</Kbd> up · <Kbd>{keys[1]}</Kbd> down
        </p>
        <p className="text-muted-foreground">
          The flow runs {flowDir === "lr" ? "left to right" : "top to bottom"}. Turn it under Options, Flow direction.
        </p>
        <p>
          <Kbd>Enter</Kbd> or <Kbd>P</Kbd> pin · <Kbd>Esc</Kbd> step back
        </p>
      </section>
    </>
  );

  return (
    <div className="fixed inset-x-0 top-0 flex h-full flex-col" style={rootStyle}>
      <header className="relative flex flex-wrap items-center gap-x-4 gap-y-2 border-b px-3 py-2 sm:px-4">
        <div className="min-w-0 basis-full sm:basis-auto">
          <h1 className="text-base font-semibold">Plan view</h1>
          {/* Wraps on a phone, so the check status at its end is never cut off;
              each item stays whole, so a line breaks only between items. */}
          <p className="text-xs text-muted-foreground sm:truncate" title={data.md}>
            <span className="whitespace-nowrap">{shownFiles}</span> ·{" "}
            <span className="whitespace-nowrap">{data.check.counts.nodes} nodes</span> ·{" "}
            <span className="whitespace-nowrap">{data.check.counts.shapes} shapes</span> ·{" "}
            {both && (
              <>
                <span className="whitespace-nowrap">{touchCount} touches</span> ·{" "}
              </>
            )}
            <span data-testid="needs-count" className="whitespace-nowrap">
              {needCount} need you
              {both &&
                ` (${sources.map((s) => `${data.nodes.filter((n) => n.needsYou && n.src === s.key).length} ${s.label}`).join(" + ")})`}
            </span>{" "}
            ·{" "}
            <span className="whitespace-nowrap">
              {data.check.ok ? "check passes" : `${data.check.problems.length} check problems`}
            </span>
          </p>
        </div>
        {sources.length > 1 && (
          <div role="group" aria-label="Which file to show" className="flex flex-wrap gap-1" data-testid="view-switch">
            {[...sources.map((s) => ({ key: s.key, label: s.label })), { key: BOTH, label: "Both" }].map((s) => (
              <Button
                key={s.key}
                size="sm"
                variant={data.view === s.key ? "default" : "outline"}
                aria-pressed={data.view === s.key}
                inactive={busy}
                onClick={() => {
                  if (data.view !== s.key) switchView(s.key);
                }}
              >
                {s.label}
              </Button>
            ))}
          </div>
        )}
        <p className="text-sm">
          <span className="font-medium">{layout === "flow" ? "Flow" : "Knowledge graph"}</span>
          {chain && !narrow && (
            <span data-testid="focus-counts">
              {" "}
              · <span className="font-medium">{titleOf(chain.focus).split(" · ")[0]}</span>: {chain.up.size} up ·{" "}
              {chain.down.size} down
            </span>
          )}
        </p>
        <div className="ml-auto flex items-center gap-2">
          {diskChanged && (
            <div role="status" className="flex items-center gap-2 rounded-3xl border border-chain px-3 py-1 text-sm">
              {narrow || diskChanged.length === 0
                ? "Changed on disk."
                : `${diskChanged.map(fileOfSrc).join(" and ")} changed on disk.`}
              <Button size="xs" onClick={() => void load()}>
                Reload
              </Button>
            </div>
          )}
          {phoneLink && (
            <Button
              size="sm"
              variant="outline"
              aria-expanded={phoneOpen}
              aria-controls="phone-panel"
              onClick={() => setPhoneOpen((o) => !o)}
            >
              Open on phone
            </Button>
          )}
          {narrow && (
            <Button
              ref={optionsButtonRef}
              size="sm"
              variant="outline"
              aria-expanded={listOpen}
              aria-controls="side-list"
              onClick={() => setListOpen((o) => !o)}
            >
              Options
            </Button>
          )}
          <label htmlFor={themeId} className="sr-only">
            Theme
          </label>
          <select
            id={themeId}
            value={themePref}
            onChange={(e) => setThemePref(e.target.value as ThemePref)}
            className="h-8 rounded-3xl border border-muted-foreground/50 bg-background px-2 text-sm focus-visible:outline-2 focus-visible:outline-ring"
          >
            <option value="dark">Mocha (dark)</option>
            <option value="light">Latte (light)</option>
            <option value="system">System theme</option>
          </select>
        </div>
        {phoneLink && phoneOpen && (
          <section
            id="phone-panel"
            aria-labelledby={`${phoneId}-h`}
            className="absolute top-full right-3 z-[60] mt-2 flex w-[min(26rem,calc(100vw-1.5rem))] flex-col gap-2 rounded-2xl border bg-popover p-3 text-sm shadow-xl"
            data-testid="phone-panel"
          >
            <h2 id={`${phoneId}-h`} className="font-semibold">
              Open on phone
            </h2>
            <p>
              {phoneLink.network === "tailnet"
                ? "Over Tailscale: the phone must be on your tailnet."
                : "Same Wi-Fi only."}{" "}
              Send a link to your phone (AirDrop or Messages), then open it there.
            </p>
            <label htmlFor={phoneId} className="text-xs font-medium text-muted-foreground">
              Plan view link
            </label>
            <Input
              id={phoneId}
              readOnly
              value={phoneLink.url}
              onFocus={(e) => e.currentTarget.select()}
              className="h-10 border-muted-foreground/50 font-mono text-xs"
            />
            {phoneLink.graph && (
              <>
                <label htmlFor={`${phoneId}-graph`} className="text-xs font-medium text-muted-foreground">
                  Graph prototype link
                </label>
                <Input
                  id={`${phoneId}-graph`}
                  readOnly
                  value={phoneLink.graph}
                  onFocus={(e) => e.currentTarget.select()}
                  className="h-10 border-muted-foreground/50 font-mono text-xs"
                />
              </>
            )}
            <p className="text-muted-foreground">
              Anyone on {phoneLink.network === "tailnet" ? "your tailnet" : "this network"} with a link can read and
              write the md. Stop the server when done.
            </p>
            <Button size="sm" variant="ghost" className="self-end" onClick={() => setPhoneOpen(false)}>
              Close
            </Button>
          </section>
        )}
      </header>

      {!data.check.ok && (
        <Alert variant="destructive" data-tone="error" className="rounded-none border-x-0">
          <AlertTitle>
            {shownFiles} {both ? "fail their" : "fails its"} check ({data.check.problems.length})
          </AlertTitle>
          <AlertDescription>
            <ul>
              {data.check.problems.slice(0, 5).map((p) => (
                <li key={p}>{p}</li>
              ))}
            </ul>
            {data.check.problems.length > 5 && <p>and {data.check.problems.length - 5} more; run edges.py to see all.</p>}
          </AlertDescription>
        </Alert>
      )}

      {panelNode && panelChain && (
        <section
          aria-label={pinned ? "Pinned node" : "Full text"}
          data-testid="top-panel"
          className={cn("overflow-y-auto border-b bg-popover px-4 py-3", narrow ? "max-h-[40%]" : "max-h-[34vh]")}
        >
          {pinned && panelFolded ? (
            <div className="flex flex-wrap items-center gap-2 text-sm">
              <span className="font-semibold">Pinned: {panelNode.title}</span>
              <span className="text-muted-foreground">
                {panelChain.up.size} up · {panelChain.down.size} down
              </span>
              <div className="ml-auto flex gap-1">
                <Button size="sm" variant="outline" aria-expanded={false} onClick={() => setPanelFolded(false)}>
                  Show the box
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  onClick={() => {
                    setPinned(null);
                    setAnnounce("Unpinned.");
                  }}
                >
                  Unpin
                </Button>
              </div>
            </div>
          ) : pinned ? (
            <div className="flex flex-col gap-2">
              <Button
                size="sm"
                variant="ghost"
                className="self-end"
                aria-expanded={true}
                onClick={() => setPanelFolded(true)}
              >
                Fold the box (more room for the graph)
              </Button>
              <div className="grid gap-4 lg:grid-cols-[minmax(0,1fr)_minmax(0,1fr)]">
                <NodeBox
                  key={panelNode.id}
                  node={panelNode}
                  mode="panel"
                  up={panelChain.up.size}
                  down={panelChain.down.size}
                  pinned
                  {...boxProps(panelNode.id)}
                />
                <details
                  ref={panelFullRef}
                  className="text-sm"
                  open={fullBesidePin}
                  onToggle={(e) => {
                    const open = e.currentTarget.open;
                    if (open !== fullBesidePin) setFullText(open ? panelNode.id : null);
                  }}
                >
                  <summary className="cursor-pointer rounded font-medium focus-visible:outline-2 focus-visible:outline-ring">
                    Full text of {panelNode.ident ?? panelNode.title}
                  </summary>
                  <div className="mt-2">
                    <Markdown lines={panelNode.body} onGo={panelLink.onGo} known={panelLink.known} />
                  </div>
                </details>
              </div>
            </div>
          ) : (
            <div className="flex flex-col gap-2 text-sm">
              <div className="flex flex-wrap items-center gap-2">
                <h2 className="text-base font-semibold">{panelNode.title}</h2>
                <span className="text-muted-foreground">
                  {panelChain.up.size} up · {panelChain.down.size} down · line {panelNode.line}
                </span>
                <div className="ml-auto flex gap-1">
                  <Button size="sm" variant="outline" onClick={() => pin(panelNode.id)}>
                    Pin <Kbd>P</Kbd>
                  </Button>
                  <Button size="sm" variant="ghost" onClick={() => setFullText(null)}>
                    Close
                  </Button>
                </div>
              </div>
              <Markdown lines={panelNode.body} onGo={panelLink.onGo} known={panelLink.known} />
            </div>
          )}
        </section>
      )}

      <main className="relative flex min-h-0 flex-1">
        <div
          ref={regionCallback}
          tabIndex={0}
          role="group"
          aria-roledescription="plan graph"
          aria-label={`Plan graph. Click or tap a node for its box and chain; again to pin. ${
            flowDir === "lr" ? "Left arrow goes up, right arrow goes down." : "Up arrow goes up, down arrow goes down."
          } Enter pins. Escape steps back.`}
          // The heading lives in the side list, which a phone draws only while it is open.
          aria-describedby={!narrow || listOpen ? "chain-list-heading" : undefined}
          className="group relative min-w-0 flex-1 overflow-hidden outline-none"
          data-testid="graph-region"
        >
          {/* The canvas covers the region's own outline, so the focus ring is
              drawn on a layer above it. */}
          <div
            aria-hidden="true"
            className="pointer-events-none absolute inset-0 z-50 hidden border-4 border-chain group-focus-visible:block"
          />
          {renderError && (
            <Alert variant="destructive" data-tone="error" className="absolute top-3 left-3 z-30 max-w-md">
              <AlertTitle>The graph could not draw</AlertTitle>
              <AlertDescription>{renderError}</AlertDescription>
            </Alert>
          )}
          {preview && (
            <div
              ref={legendRef}
              className="absolute top-3 left-3 z-20 max-w-[calc(100%-1.5rem)] rounded-2xl border-2 border-dashed border-preview bg-background/95 px-3 py-2 text-sm shadow-sm sm:max-w-sm"
              data-testid="preview-legend"
            >
              <p className="font-medium">
                Preview: option {preview.option} of {titleOf(preview.id).split(" · ")[0]}
              </p>
              <p>
                <span className="font-semibold text-preview">Dashed purple</span> = would change (
                {previewTargets.size}):{" "}
                {[...previewTargets].map((t) => titleOf(t).split(" · ")[0]).join(", ") || "none named"}
              </p>
              <p className="text-muted-foreground">Esc or click the option again to stop.</p>
            </div>
          )}

          {/* Keyed by node, as is the sheet below: another node's box opens at its title, not at the last one's scroll. */}
          {boxNode && boxChain && boxPlace && (
            <div
              key={boxNode.id}
              ref={frameRef}
              className="absolute z-30 overflow-y-auto overscroll-contain rounded-2xl"
              style={{ right: boxPlace.right, top: boxPlace.top, width: BOX_W, maxHeight: boxPlace.maxHeight }}
              data-testid="box-frame"
            >
              <NodeBox
                node={boxNode}
                mode="beside"
                up={boxChain.up.size}
                down={boxChain.down.size}
                pinned={false}
                {...boxProps(boxNode.id)}
              />
            </div>
          )}

          {boxNode && boxChain && asSheet && (
            <div
              key={boxNode.id}
              ref={sheetRef}
              // Above the zoom strip, so Fit and Whole file stay in reach while the sheet is open.
              className="absolute inset-x-0 bottom-14 z-30 max-h-[55%] overflow-y-auto overscroll-contain rounded-t-2xl"
              data-testid="box-sheet"
            >
              <NodeBox
                node={boxNode}
                mode="sheet"
                up={boxChain.up.size}
                down={boxChain.down.size}
                pinned={false}
                {...boxProps(boxNode.id)}
              />
            </div>
          )}

          {navList && listPlace && (
            <div
              className="absolute z-40 rounded-2xl border bg-popover p-2 text-sm shadow-xl"
              style={{ left: listPlace.left, top: listPlace.top, width: Math.min(300, (region?.width ?? 300) - 16) }}
            >
              <p id="nav-list-label" className="px-2 pb-1 text-xs font-medium text-muted-foreground">
                {navList.items.length} {navList.dir} from {titleOf(navList.from).split(" · ")[0]} —{" "}
                {narrow ? "tap one" : "↑ ↓ then Enter, or click one"}
              </p>
              <ul
                ref={listRef}
                role="listbox"
                tabIndex={0}
                aria-labelledby="nav-list-label"
                aria-activedescendant={`nav-opt-${navList.items[navList.active]}`}
                className="max-h-72 overflow-y-auto outline-none focus-visible:ring-2 focus-visible:ring-ring rounded-xl"
                onKeyDown={(e) => {
                  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                    e.preventDefault();
                    const step = e.key === "ArrowDown" ? 1 : -1;
                    setNavList((l) =>
                      l ? { ...l, active: (l.active + step + l.items.length) % l.items.length } : l,
                    );
                  } else if (e.key === "Enter") {
                    e.preventDefault();
                    pick(navList.items[navList.active]);
                  } else if (e.key === "Escape" || e.key === "Tab") {
                    e.preventDefault();
                    setNavList(null);
                    regionRef.current?.focus({ preventScroll: true });
                  }
                }}
              >
                {navList.items.map((id, i) => (
                  <li
                    key={id}
                    id={`nav-opt-${id}`}
                    role="option"
                    aria-selected={i === navList.active}
                    className={cn(
                      "cursor-pointer rounded-lg px-2 py-1.5 leading-snug",
                      i === navList.active ? "bg-primary text-primary-foreground" : "hover:bg-muted",
                    )}
                    onClick={() => pick(id)}
                  >
                    {titleOf(id)}
                  </li>
                ))}
              </ul>
            </div>
          )}

          {/* The canvas comes last in the DOM, so Tab reaches the box before
              the canvas's zoom buttons. */}
          {layout === "graph" ? (
            <PlanCosmosCanvas
              ref={canvasRef}
              graph={graph}
              input={cosmosInput}
              named={named}
              favoured={favoured}
              labelAllow={labelAllow}
              labelBudget={Number.POSITIVE_INFINITY}
              clusters={clusters}
              touches={touchLinks}
              touchFocus={focusId}
              fitIds={chain ? [...chain.all] : null}
              coveredBy={coveredBy}
              onNodeClick={onNodeClick}
              onBackgroundClick={onBackgroundClick}
              onCamera={onCamera}
              onReady={() => setCameraTick((t) => t + 1)}
              onError={setRenderError}
            />
          ) : flow.layout ? (
            <FlowCanvas
              ref={canvasRef}
              data={view}
              layout={flow.layout}
              areaLabel={(key) => `${sourceLabel(key) || key} · ${fileOfSrc(key)}`}
              palette={palette}
              chain={chain}
              selected={selected}
              preview={preview ? { from: preview.id, targets: previewTargets, option: preview.option } : null}
              counted={counted}
              labels={opts.labels}
              groups={
                opts.group
                  ? {
                      of: (id) => {
                        const n = byId.get(id);
                        return n ? sectionOf(n) : null;
                      },
                      name: (sec) => titleOf(sec).split(" · ")[0],
                    }
                  : null
              }
              onNodeClick={onNodeClick}
              onBackgroundClick={onBackgroundClick}
              onCamera={onCamera}
              titleOf={titleOf}
              unblocksOf={unblocksOf}
              fitTarget={fitTarget}
              coveredBy={coveredBy}
            />
          ) : (
            <Alert variant="destructive" data-tone="error" className="m-4 max-w-lg">
              <AlertTitle>Flow cannot be drawn</AlertTitle>
              <AlertDescription>{flow.error}</AlertDescription>
            </Alert>
          )}
        </div>

        {(!narrow || listOpen) && (
          <aside
            id="side-list"
            className={cn(
              "flex flex-col gap-4 overflow-y-auto p-4 text-sm",
              narrow ? "absolute inset-0 z-40 bg-background" : "w-80 shrink-0 border-l",
            )}
            aria-label="Options and the chain as a list"
          >
            {narrow && (
              <Button size="sm" variant="outline" className="self-end" onClick={closeList}>
                Close
              </Button>
            )}
            {sideList}
          </aside>
        )}
      </main>

      <footer className="flex flex-col gap-2 border-t px-3 pt-2 pb-[max(0.5rem,env(safe-area-inset-bottom))] sm:px-4">
        {notice && (
          <div
            role={notice.tone === "error" ? "alert" : "status"}
            data-tone={notice.tone === "error" ? "error" : undefined}
            className={cn(
              "flex flex-wrap items-center gap-2 rounded-2xl border px-3 py-2 text-sm",
              notice.tone === "error" ? "border-destructive text-destructive" : "border-chain",
            )}
          >
            <span>{notice.text}</span>
            {notice.problems && notice.problems.length > 0 && (
              <span className="text-xs">{notice.problems.join(" · ")}</span>
            )}
            {notice.conflict && (
              <Button size="xs" onClick={() => void load().then(() => setNotice(null))}>
                Reload
              </Button>
            )}
            <Button size="xs" variant="ghost" className="ml-auto" onClick={() => setNotice(null)}>
              Dismiss
            </Button>
          </div>
        )}
        <form
          className="flex items-center gap-2"
          data-testid="thought-form"
          onSubmit={(e) => {
            e.preventDefault();
            // Two submits in one tick (a fast double Enter) see the same state; the ref sees the first.
            if (cannotAddThought || thoughtSendingRef.current) return;
            thoughtSendingRef.current = true;
            void (async () => {
              try {
                let text = thought.trim();
                if (thoughtPicture) {
                  const path = await savePicture(thoughtSrc, thoughtPicture);
                  if (path === null) return;
                  text = `${text}${text ? "\n" : ""}![Screenshot](${path})`;
                }
                const ok = await write(
                  "/api/thought",
                  { text },
                  `Thought added at the end of ${fileOfSrc(thoughtSrc)}.`,
                  true,
                  thoughtSrc,
                );
                if (ok) {
                  setThought("");
                  setThoughtPicture(null);
                }
              } finally {
                thoughtSendingRef.current = false;
              }
            })();
          }}
        >
          <label htmlFor={thoughtId} className="sr-only shrink-0 text-sm font-medium sm:not-sr-only">
            A general thought
          </label>
          <Input
            id={thoughtId}
            value={thought}
            onChange={(e) => setThought(e.target.value)}
            onPaste={(e) => {
              const f = pastedFile(e);
              if (!f) return;
              e.preventDefault();
              holdPicture(f).then(setThoughtPicture, (err: unknown) => refusePicture(err instanceof Error ? err.message : String(err)));
            }}
            placeholder={
              narrow
                ? `A general thought, into ${fileOfSrc(thoughtSrc)}…`
                : `Added under “General thoughts” at the end of ${fileOfSrc(thoughtSrc)}. Paste a screenshot here too.`
            }
            className="h-10 border-muted-foreground/50"
          />
          <PictureAttach
            held={thoughtPicture}
            busy={busy}
            onHold={setThoughtPicture}
            onRefuse={refusePicture}
            onDrop={() => setThoughtPicture(null)}
            where="the thought"
          />
          <Button type="submit" size="sm" className="h-10" inactive={cannotAddThought}>
            Add
          </Button>
        </form>
      </footer>

      {isPending && pendingAt && (
        <span
          aria-hidden="true"
          data-testid="pending-mark"
          className="pointer-events-none fixed z-[70] size-4 rounded-full border-2 border-chain border-t-transparent motion-safe:animate-spin"
          style={{ left: pendingAt.x + 10, top: pendingAt.y + 10 }}
        />
      )}

      {picture && (
        <div
          role="dialog"
          aria-modal="true"
          aria-label={`Picture: ${picture.label}`}
          data-testid="picture"
          className="fixed inset-0 z-[80] flex flex-col bg-background p-3"
          onClick={() => setPicture(null)}
        >
          <div className="flex items-center gap-2">
            <p className="font-medium">{picture.label}</p>
            <Button size="sm" className="ml-auto" autoFocus onClick={() => setPicture(null)}>
              Close <Kbd>Esc</Kbd>
            </Button>
          </div>
          <img
            src={picture.url}
            alt={picture.label}
            className="mt-2 min-h-0 flex-1 object-contain"
            onClick={(e) => e.stopPropagation()}
          />
        </div>
      )}

      <div aria-live="polite" className="sr-only" data-testid="announce">
        {announce}
      </div>
    </div>
  );
}
