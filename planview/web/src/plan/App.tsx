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
import { type CanvasHandle, type Insets, PlanCosmosCanvas } from "@/features/graph/PlanCosmosCanvas";
import { toGraphology } from "@/features/graph/toGraphology";
import { cn } from "@/lib/utils";
import {
  type EdgeKind,
  fetchGraph,
  fetchHash,
  fetchPhoneLink,
  type PlanData,
  postWrite,
  WriteError,
  type WritePath,
} from "./api";
import { buildIndex, byDistance, chainOf, neighbours, throughHubs, waitsOf } from "./chain";
import { FlowCanvas } from "./FlowCanvas";
import { FlowCycleError, type FlowDir, flowLayout } from "./flowLayout";
import { nodeKind, planPalette } from "./kinds";
import { Markdown } from "./Markdown";
import { NodeBox } from "./NodeBox";
import { type OptionChange, OptionsPanel } from "./OptionsPanel";
import { deriveView, loadOptions, maxDepth, saveOptions, sectionOf, type ViewOptions } from "./options";
import { drawnKinds, planCosmos, toView } from "./planCosmos";

const POLL_MS = 2000;
const BOX_W = 340;
/** The box stops this far above the canvas bottom, so the zoom buttons stay in reach. */
const ZOOM_BAR_H = 64;
/** Below this width the side list folds away and the box becomes a bottom sheet. */
const NARROW_QUERY = "(max-width: 700px)";
const DARK_QUERY = "(prefers-color-scheme: dark)";
/** Portrait: the view is at least as tall as it is wide (DL-470). */
const PORTRAIT_QUERY = "(orientation: portrait)";
const THEME_KEY = "planview-theme";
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
const subscribePortrait = subscribeQuery(PORTRAIT_QUERY);

function useNarrow(): boolean {
  return useSyncExternalStore(subscribeNarrow, () => window.matchMedia(NARROW_QUERY).matches);
}

/** The flow runs along the screen's longer side, and re-lays when it turns or resizes (DL-470). */
function useFlowDir(): FlowDir {
  const portrait = useSyncExternalStore(subscribePortrait, () => window.matchMedia(PORTRAIT_QUERY).matches);
  return portrait ? "tb" : "lr";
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
  const [diskChanged, setDiskChanged] = useState(false);
  const hashRef = useRef<string | null>(null);
  const writingRef = useRef(false);
  const queueRef = useRef<Promise<unknown>>(Promise.resolve());
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<Notice | null>(null);

  const [opts, setOpts] = useState<ViewOptions>(loadOptions);
  const layout = opts.layout;
  const [themePref, setThemePref] = useTheme();
  const narrow = useNarrow();
  const flowDir = useFlowDir();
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
  const [phoneLink, setPhoneLink] = useState<string | null>(null);
  const [phoneOpen, setPhoneOpen] = useState(false);
  const [, setCameraTick] = useState(0);
  const [thought, setThought] = useState("");
  const [isPending, startTransition] = useTransition();
  const [pendingAt, setPendingAt] = useState<{ x: number; y: number } | null>(null);

  const canvasRef = useRef<CanvasHandle>(null);
  const regionRef = useRef<HTMLDivElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  const sheetRef = useRef<HTMLDivElement>(null);
  const legendRef = useRef<HTMLDivElement>(null);
  const followRef = useRef(false);
  const thoughtId = useId();
  const jumpId = useId();
  const themeId = useId();
  const phoneId = useId();

  const load = useCallback(async () => {
    try {
      const d = await fetchGraph();
      hashRef.current = d.hash;
      setData(d);
      setLoadError(null);
      setDiskChanged(false);
    } catch (err) {
      setLoadError(err instanceof Error ? err.message : String(err));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  // The phone link exists only when the server runs with --lan, and only the
  // page on the Mac is given it.
  useEffect(() => {
    fetchPhoneLink()
      .then(setPhoneLink)
      .catch(() => setPhoneLink(null));
  }, []);

  // The md is the database: an edit on disk shows a reload note.
  useEffect(() => {
    const timer = window.setInterval(() => {
      if (writingRef.current || hashRef.current === null) return;
      fetchHash()
        .then((h) => {
          if (!writingRef.current && h !== hashRef.current) setDiskChanged(true);
        })
        .catch(() => setDiskChanged(true));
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
  const palette = useMemo(() => (data ? planPalette(data) : new Map<string, string>()), [data]);
  const titleOf = useCallback(
    (id: string) => byIdAll.get(id)?.title ?? byId.get(id)?.title ?? id,
    [byId, byIdAll],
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

  const pinnedChain = useMemo(
    () => (chainIndex && pinned && byId.has(pinned) ? chainOf(chainIndex, pinned, limit) : null),
    [chainIndex, pinned, limit, byId],
  );
  const visible = useMemo<ReadonlySet<string>>(
    () => pinnedChain?.all ?? new Set(byId.keys()),
    [pinnedChain, byId],
  );
  const focusId = pinned ?? selected;
  const chain = useMemo(
    () => (chainIndex && focusId && byId.has(focusId) ? chainOf(chainIndex, focusId, limit) : null),
    [chainIndex, focusId, limit, byId],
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
  const structureKey = view
    ? `${opts.group}|${view.nodes.map((n) => `${n.id}:${n.title}`).join(",")}|${view.edges
        .filter((e) => drawKinds.has(e.kind))
        .map((e) => `${e.kind}:${e.from}>${e.to}`)
        .join(",")}`
    : "";
  // biome-ignore lint/correctness/useExhaustiveDependencies: keyed on structure on purpose
  const graph = useMemo(() => (view ? toGraphology(toView(view, drawKinds)) : null), [structureKey]);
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
  const clusters = useMemo(() => {
    if (!opts.group || !cosmosInput) return null;
    const ranks = [...new Set(cosmosInput.indexToId.map(sectionRank).filter((r): r is number => r !== null))].sort(
      (a, b) => a - b,
    );
    return cosmosInput.indexToId.map((id) => {
      const r = sectionRank(id);
      return r === null ? undefined : ranks.indexOf(r);
    });
    // Read when the layout starts; the graph's identity already follows `group`.
    // biome-ignore lint/correctness/useExhaustiveDependencies: see above
  }, [graph, opts.group]);

  const named = useMemo<ReadonlySet<string>>(
    () => new Set([focusId].filter((x): x is string => x !== null)),
    [focusId],
  );
  const favoured = useMemo<ReadonlySet<string>>(() => chain?.all ?? new Set(), [chain]);
  const labelAllow = useMemo<ReadonlySet<string> | null>(() => {
    if (opts.labels === "all") return null;
    if (chain) return chain.all;
    return new Set((view?.nodes ?? []).filter((n) => n.kind === "group").map((n) => n.id));
  }, [opts.labels, chain, view]);

  const flow = useMemo(() => {
    if (!index) return null;
    try {
      return {
        layout: flowLayout(
          index,
          visible,
          (id) => byId.get(id)?.kind === "group",
          opts.group ? sectionRank : null,
          flowDir,
        ),
        error: null,
      };
    } catch (err) {
      if (err instanceof FlowCycleError) return { layout: null, error: err.message };
      throw err;
    }
  }, [index, visible, byId, opts.group, sectionRank, flowDir]);

  const boxOpen = !navList && !pinned && selected !== null && fullText !== selected;

  /** What covers the canvas right now, so framing and revealing avoid it. */
  const coveredBy = useCallback((): Insets => {
    const legend = legendRef.current?.offsetHeight ?? 0;
    const top = legend > 0 ? legend + 16 : 0;
    if (narrow) return { top, bottom: sheetRef.current?.offsetHeight ?? 0 };
    if (boxOpen || preview) return { top, right: BOX_W + 16 };
    return { top };
  }, [narrow, preview, boxOpen]);

  // ------------------------------------------------------------ actions

  const say = useCallback(
    (id: string) => {
      if (!chainIndex || !view || !index) return;
      const c = chainOf(chainIndex, id, limit);
      let line = `${titleOf(id)}. ${c.up.size} up, ${c.down.size} down.`;
      if (hasWaits) {
        const w = waitsOf(view, index.order, id);
        line += ` Waits on ${w.on.length}. ${w.by.length} ${w.by.length === 1 ? "waits" : "wait"} on it.`;
      }
      setAnnounce(line);
    },
    [chainIndex, view, index, limit, titleOf, hasWaits],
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
      if (pinned && !visible.has(id)) setPinned(null);
      setSelected(id);
      setPreview(null);
      setNavList(null);
      setListOpen(false);
      say(id);
      window.requestAnimationFrame(() => canvasRef.current?.reveal(id, coveredBy()));
    },
    [resolve, titleOf, pinned, visible, say, coveredBy],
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
    setSelected(null);
    setPreview(null);
  }, [pinned]);

  const onCamera = useCallback(() => {
    if (followRef.current) setCameraTick((t) => t + 1);
  }, []);

  const stepBack = useCallback(() => {
    if (phoneOpen) return setPhoneOpen(false);
    if (listOpen) return setListOpen(false);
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
  }, [phoneOpen, listOpen, navList, preview, fullText, pinned, selected]);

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
      const items = neighbours(index, from, dir, visible);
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
    [index, focusId, visible, pinned, pin, goTo, titleOf, coveredBy],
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

  // Pinning filters the view to the chain, and the chain then fills what is
  // left of the canvas, in both layouts. Runs after the top panel has taken
  // its height, before the browser paints.
  // coveredBy is read, not watched: a pin changes the frame, a sheet opening
  // or closing does not.
  // biome-ignore lint/correctness/useExhaustiveDependencies: see above
  useLayoutEffect(() => {
    if (layout === "graph") canvasRef.current?.fit(pinnedChain ? [...pinnedChain.all] : null, coveredBy());
    else if (pinnedChain) canvasRef.current?.fit(null, coveredBy());
  }, [pinnedChain, layout, panelFolded]);

  // A click: the node and its immediate neighbours stay in the part the box
  // (docked right, or a sheet on a phone) leaves free.
  // biome-ignore lint/correctness/useExhaustiveDependencies: on selection only
  useLayoutEffect(() => {
    if (!selected || pinned || !index) return;
    const near = [selected, ...neighbours(index, selected, "up", visible), ...neighbours(index, selected, "down", visible)];
    canvasRef.current?.fitNear(near, coveredBy());
  }, [selected, pinned]);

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
      if (t?.closest("input, textarea, select, [contenteditable='true'], [role='listbox']")) return;
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      if (e.key === "Escape") {
        stepBack();
        return;
      }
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
      // The arrows follow the flow (DL-470 item 3): ← → in landscape, ↑ ↓ in portrait.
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
   * One write at a time, each with the hash the last one returned, so quick
   * switches in the options panel never refuse each other. `reload` reads the
   * file back (a comment or a choice shows in the box); the end sections
   * change nothing on screen, so they only take the new hash.
   */
  const write = useCallback(
    (
      path: WritePath,
      body: Record<string, string | undefined>,
      done: string | null,
      reload = true,
    ): Promise<boolean> => {
      const run = async (): Promise<boolean> => {
        const hash = hashRef.current;
        if (hash === null) return false;
        writingRef.current = true;
        setBusy(true);
        try {
          const h = await postWrite(path, { ...body, hash });
          hashRef.current = h;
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
      const next = queueRef.current.then(run, run);
      queueRef.current = next;
      return next;
    },
    [load],
  );

  const changeOption = useCallback(
    (next: ViewOptions, change: OptionChange) => {
      setOpts(next);
      saveOptions(next);
      const words = `${OPTION_WORDS[change.option] ?? change.option}${change.item ? ` ${titleOf(change.item).split(" · ")[0]}` : ""}: ${change.value}`;
      void write(
        "/api/use",
        { option: change.option, value: change.value, from: change.from, item: change.item, focus: focusId ?? undefined },
        null,
        false,
      ).then((ok) => {
        if (ok) setLogged(`Logged: ${words}.`);
      });
    },
    [write, titleOf, focusId],
  );

  const buildOption = useCallback(
    (option: string, value: string | undefined, note: string) =>
      write(
        "/api/build",
        { option, value, note },
        `Written under “Build into Hylla”: ${OPTION_WORDS[option] ?? "which edge kinds the chain counts"}.`,
        false,
      ),
    [write],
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
  const region = regionRef.current?.getBoundingClientRect();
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
  // neighbours in what is left, so the box never covers them.
  const boxPlace =
    boxId === null || narrow || !region
      ? null
      : { left: region.width - BOX_W - 8, top: 8, maxHeight: region.height - 8 - ZOOM_BAR_H };
  const listPlace = navList ? place(navList.from, navList.dir, Math.min(300, (region?.width ?? 300) - 16)) : null;

  const boxNode = boxId ? byId.get(boxId) : undefined;
  const boxChain = boxId ? chainOf(chainIndex, boxId, limit) : null;
  const panelId = pinned ?? fullText;
  const panelNode = panelId ? byId.get(panelId) : undefined;
  const panelChain = panelId ? chainOf(chainIndex, panelId, limit) : null;
  const waitsFor = (id: string) => (hasWaits ? waitsOf(view, index.order, id) : null);

  const boxProps = (id: string) => ({
    preview: preview?.id === id ? preview.option : null,
    busy,
    known,
    titleOf,
    onGo: goTo,
    waits: waitsFor(id),
    onPreview: (label: string | null) => setPreview(label ? { id, option: label } : null),
    onChoose: (label: string) =>
      void write(
        "/api/choose",
        { id, option: label },
        label === "ok"
          ? `Wrote “ok” for ${titleOf(id)} in YOUR ANSWERS.`
          : `Wrote option ${label} for ${titleOf(id)} in YOUR ANSWERS.`,
      ),
    onComment: (text: string) =>
      write("/api/comment", { id, text }, `Comment added under ${titleOf(id)}.`),
    onBuild: (note: string) =>
      write(
        "/api/build",
        { item: id, layout, note },
        `Written under “Build into Hylla”: ${titleOf(id).split(" · ")[0]}.`,
        false,
      ),
    onPin: () => pin(id),
    onUnpin: () => {
      setPinned(null);
      setAnnounce("Unpinned.");
      regionRef.current?.focus({ preventScroll: true });
    },
    onFullText: () => {
      setSelected(id);
      setFullText((f) => (f === id ? null : id));
      if (pinned === id) setPinned(null);
    },
    onClose: () => {
      setSelected(null);
      setPreview(null);
    },
  });

  const legend = [...palette.entries()];
  const groups = view.nodes.filter((n) => n.kind === "group");
  const readFirst = view.nodes.filter((n) => n.kind === "context");
  const sections = (data.nodes ?? []).filter((n) => n.kind === "group" && n.id.startsWith("sec-"));
  const focusWaits = chain ? waitsFor(chain.focus) : null;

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
                  {n.title}
                </option>
              ))}
            </optgroup>
          )}
          {groups.map((g) => (
            <optgroup key={g.id} label={g.title}>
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
        sections={sections.map((s) => ({ id: s.id, title: s.title }))}
        folded={derived.folded}
        loopsDropped={derived.loopsDropped}
        busy={busy}
        logged={logged}
        onChange={changeOption}
        onBuild={buildOption}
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
        {counted.has("changes") && <p>Dash-dot = an option there changes it (counted in the options).</p>}
        <p>
          <span className="font-semibold text-wait">Dotted amber</span> = blocked by: a wait, not a dependency. It never sets a column.
          {!hasWaits && <span className="text-muted-foreground"> None in this file.</span>}
        </p>
        <p>
          <span className="font-semibold text-preview">Dashed purple</span> = an option you are previewing would change it.
        </p>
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
          The flow runs along the longer side of the screen: left to right when it is wide, top to bottom when it is tall.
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
          <p className="truncate text-xs text-muted-foreground" title={data.md}>
            {data.md.split("/").pop()} · {data.check.counts.nodes} nodes · {data.check.counts.shapes} shapes ·{" "}
            {data.check.ok ? "check passes" : `${data.check.problems.length} check problems`}
          </p>
        </div>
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
              {narrow ? "Changed on disk." : "PLANNING.md changed on disk."}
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
            <p>Same Wi-Fi only. Send this link to your phone (AirDrop or Messages), then open it there.</p>
            <label htmlFor={phoneId} className="text-xs font-medium text-muted-foreground">
              Phone link
            </label>
            <Input
              id={phoneId}
              readOnly
              value={phoneLink}
              onFocus={(e) => e.currentTarget.select()}
              className="h-10 border-muted-foreground/50 font-mono text-xs"
            />
            <p className="text-muted-foreground">Anyone on this network with the link can read and write the md. Stop the server when done.</p>
            <Button size="sm" variant="ghost" className="self-end" onClick={() => setPhoneOpen(false)}>
              Close
            </Button>
          </section>
        )}
      </header>

      {!data.check.ok && (
        <Alert variant="destructive" data-tone="error" className="rounded-none border-x-0">
          <AlertTitle>PLANNING.md fails its check ({data.check.problems.length})</AlertTitle>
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
                  node={panelNode}
                  mode="panel"
                  up={panelChain.up.size}
                  down={panelChain.down.size}
                  pinned
                  {...boxProps(panelNode.id)}
                />
                <details className="text-sm">
                  <summary className="cursor-pointer rounded font-medium focus-visible:outline-2 focus-visible:outline-ring">
                    Full text of {panelNode.ident ?? panelNode.title}
                  </summary>
                  <div className="mt-2">
                    <Markdown lines={panelNode.body} onGo={goTo} known={known} />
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
              <Markdown lines={panelNode.body} onGo={goTo} known={known} />
            </div>
          )}
        </section>
      )}

      <main className="relative flex min-h-0 flex-1">
        <div
          ref={regionRef}
          tabIndex={0}
          role="group"
          aria-roledescription="plan graph"
          aria-label={`Plan graph. Click or tap a node for its box and chain; again to pin. ${
            flowDir === "lr" ? "Left arrow goes up, right arrow goes down." : "Up arrow goes up, down arrow goes down."
          } Enter pins. Escape steps back.`}
          aria-describedby="chain-list-heading"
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

          {boxNode && boxChain && boxPlace && (
            <div
              className="absolute z-30 overflow-y-auto overscroll-contain rounded-2xl"
              style={{ left: boxPlace.left, top: boxPlace.top, width: BOX_W, maxHeight: boxPlace.maxHeight }}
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

          {boxNode && boxChain && narrow && (
            <div
              ref={sheetRef}
              className="absolute inset-x-0 bottom-0 z-30 max-h-[55%] overflow-y-auto overscroll-contain rounded-t-2xl"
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
                {navList.items.length} {navList.dir} from {titleOf(navList.from).split(" · ")[0]} — ↑ ↓ then Enter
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
              <Button size="sm" variant="outline" className="self-end" onClick={() => setListOpen(false)}>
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
            void write("/api/thought", { text: thought }, "Thought added at the end of PLANNING.md.").then(
              (ok) => {
                if (ok) setThought("");
              },
            );
          }}
        >
          <label htmlFor={thoughtId} className="sr-only shrink-0 text-sm font-medium sm:not-sr-only">
            A general thought
          </label>
          <Input
            id={thoughtId}
            value={thought}
            onChange={(e) => setThought(e.target.value)}
            placeholder={narrow ? "A general thought…" : "Added under “General thoughts” at the end of the file"}
            className="h-10 border-muted-foreground/50"
          />
          <Button type="submit" size="sm" className="h-10" disabled={busy || thought.trim() === ""}>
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

      <div aria-live="polite" className="sr-only" data-testid="announce">
        {announce}
      </div>
    </div>
  );
}
