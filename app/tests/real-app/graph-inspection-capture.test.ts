import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { expect, it } from "vitest";
import { WebDriver } from "./webdriver";

const ROOT = '[data-testid="node-inspection-comparison"]';
const FIXTURE_LABEL =
  "Illustrative six-node example. Not corpus or board evidence. No recorded times.";
type Bounds = { x: number; y: number; width: number; height: number };
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;
const DRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;

it.skipIf(!DRIVER && !SHOTS)(
  "captures both illustrative inspectors on the real desktop",
  async () => {
    if (!DRIVER || !SHOTS)
      throw new Error(
        "HYLLA_REALAPP_WEBDRIVER and HYLLA_REALAPP_SHOTS are required",
      );
    mkdirSync(SHOTS, { recursive: true });
    const wd = await WebDriver.open(DRIVER);
    let failed = false;
    // A cleanup failure fails the test only when nothing failed before it; it
    // is thrown after the cleanup, so it never hides the first failure.
    let cleanupFailure: unknown;
    const evidence: Record<string, unknown> = {
      data: FIXTURE_LABEL,
    };
    const save = () =>
      writeFileSync(
        path.join(SHOTS, "graph-inspection.json"),
        JSON.stringify(evidence, null, 2),
      );
    function errorDetails(error: unknown, seen = new Set<unknown>()): unknown {
      if (!(error instanceof Error))
        return { type: typeof error, value: String(error) };
      if (seen.has(error)) return { name: error.name, circularCause: true };
      seen.add(error);
      return {
        name: error.name,
        message: error.message,
        stack: error.stack,
        ...("cause" in error ? { cause: errorDetails(error.cause, seen) } : {}),
      };
    }
    const requests: Record<string, unknown>[] = [];
    evidence.requests = requests;
    async function observedRun<T>(
      script: string,
      ...args: unknown[]
    ): Promise<T> {
      const observation: Record<string, unknown> = {
        attempt: requests.length + 1,
        script,
        args,
        start: new Date().toISOString(),
        status: "pending",
      };
      requests.push(observation);
      save();
      try {
        const value = await wd.run<T>(script, ...args);
        observation.value = value === undefined ? { undefined: true } : value;
        observation.type = typeof value;
        observation.status = "returned";
        return value;
      } catch (error) {
        observation.error = errorDetails(error);
        observation.status = "rejected";
        throw error;
      } finally {
        observation.end = new Date().toISOString();
      }
    }
    async function click(css: string) {
      await wd.click(await wd.until(css, () => wd.find(css)));
    }
    async function navigationDOM() {
      return wd.run(
        `const describe = e => ({
        tag: e.tagName, role: e.getAttribute('role'),
        label: e.getAttribute('aria-label'), text: (e.textContent ?? '').trim().slice(0, 160),
        panel: e.getAttribute('data-panel-id'), pressed: e.getAttribute('aria-pressed'),
        selected: e.getAttribute('aria-selected'), hidden: e.getAttribute('aria-hidden'),
        sidebar: e.closest('aside[data-sidebar-group]')?.getAttribute('data-sidebar-group') ?? null,
        box: (() => { const b = e.getBoundingClientRect(); return { x: b.x, y: b.y, width: b.width, height: b.height }; })()
      });
      const collect = selector => {
        const all = [...document.querySelectorAll(selector)];
        return { total: all.length, omitted: Math.max(0, all.length - 80), items: all.slice(0, 80).map(describe) };
      };
      const marker = document.querySelector('[data-realapp-hylla-tab]');
      const ancestors = [];
      for (let e = marker; e && ancestors.length < 8; e = e.parentElement) ancestors.push(describe(e));
      return {
        url: location.href, visibility: document.visibilityState,
        viewport: { width: innerWidth, height: innerHeight, dpr: devicePixelRatio },
        helperMarker: marker ? describe(marker) : null, markerAncestors: ancestors,
        sidebars: collect('aside[data-sidebar-group]'),
        buttons: collect('button, [role="button"]'),
        roles: collect('[role]'),
        selectedTabs: collect('[role="tab"][aria-selected="true"], [data-sidebar-rail] button[aria-pressed="true"]'),
        graphPanels: collect('[data-sidebar-rail] button[data-panel-id="graph"]'),
        graphSurfaces: collect('[data-feature-surface="graph"]'),
        comparison: collect(arguments[0])
      };`,
        ROOT,
      );
    }
    async function state() {
      return wd.run<{
        viewport: { width: number; height: number; dpr: number };
        layout: string | null;
        heading: string | null;
        selected: string[];
        canvas: Bounds | null;
        root: Bounds | null;
        inspector: Bounds | null;
        content: string | null;
        visibleCanvas: Bounds | null;
        uncoveredArea: number;
        camera: unknown;
      }>(
        `const root = document.querySelector(arguments[0]);
      const canvas = root?.querySelector('[data-testid="cosmos-graph"] canvas');
      const inspector = root?.querySelector('section[aria-label="Node inspection"]');
      const bounds = e => { const b = e?.getBoundingClientRect(); return b ? { x: b.x, y: b.y, width: b.width, height: b.height } : null; };
      const intersection = (a, b) => {
        if (!a || !b) return null;
        const x = Math.max(a.x, b.x), y = Math.max(a.y, b.y);
        return { x, y, width: Math.max(0, Math.min(a.x + a.width, b.x + b.width) - x),
          height: Math.max(0, Math.min(a.y + a.height, b.y + b.height) - y) };
      };
      let visibleCanvas = intersection(bounds(canvas), { x: 0, y: 0, width: innerWidth, height: innerHeight });
      for (let e = canvas?.parentElement; e; e = e.parentElement) {
        const style = getComputedStyle(e);
        if (/(hidden|clip|auto|scroll)/.test(style.overflowX + style.overflowY))
          visibleCanvas = intersection(visibleCanvas, bounds(e));
      }
      const covered = intersection(visibleCanvas, bounds(inspector));
      return {
        viewport: { width: innerWidth, height: innerHeight, dpr: devicePixelRatio },
        layout: root?.querySelector('section[aria-label="Node inspection"]')?.getAttribute('data-layout') ?? null,
        heading: root?.querySelector('section[aria-label="Node inspection"] h2')?.textContent ?? null,
        selected: [...(root?.querySelectorAll('details button[aria-pressed="true"]') ?? [])].map(e => e.textContent.trim()),
        canvas: bounds(canvas), root: bounds(root), inspector: bounds(inspector),
        content: inspector?.textContent ?? null,
        visibleCanvas,
        uncoveredArea: visibleCanvas ? visibleCanvas.width * visibleCanvas.height - (covered ? covered.width * covered.height : 0) : 0,
        camera: window.__hyllaInspectionCamera?.() ?? null
      };`,
        ROOT,
      );
    }
    // References stay in this comparison capture, never in the application.
    const probeKey = "__hyllaGraphInspectionCaptureFocus";
    const focusSnapshot = `const describe = e => {
      if (!e) return null;
      const b = e.getBoundingClientRect(), style = getComputedStyle(e);
      return { tag: e.tagName, id: e.id, role: e.getAttribute('role'),
        isConnected: e.isConnected, tabIndex: e.tabIndex,
        disabled: e.matches(':disabled'), ariaDisabled: e.getAttribute('aria-disabled'),
        inert: e.inert === true, display: style.display, visibility: style.visibility,
        bounds: { x: b.x, y: b.y, width: b.width, height: b.height } };
    };
    const snapshot = () => {
      const matches = [...document.querySelectorAll(arguments[0])];
      const selected = matches[0] ?? null;
      const original = window[arguments[1]]?.node ?? null;
      const ancestors = [];
      let omittedAncestors = 0;
      for (let e = selected; e; e = e.parentElement) {
        if (ancestors.length < 16) ancestors.push(describe(e));
        else omittedAncestors++;
      }
      return { selector: arguments[0], selectorCount: matches.length,
        selected: describe(selected), original: describe(original),
        sameNode: original !== null && selected === original,
        activeElement: describe(document.activeElement),
        focused: selected !== null && document.activeElement === selected,
        originalFocused: original !== null && document.activeElement === original,
        ancestors, omittedAncestors, documentHasFocus: document.hasFocus() };
    };`;
    try {
      await wd.windowShowing(/^\/$/);
      // Window rect includes native chrome; the comparison uses a measured CSS viewport.
      for (let attempt = 0; attempt < 3; attempt++) {
        const viewport = await observedRun<{ width: number; height: number }>(
          "return { width: innerWidth, height: innerHeight };",
        );
        if (viewport.width === 1280 && viewport.height === 800) break;
        const rect = await wd.size();
        await wd.setSize(
          rect.width + 1280 - viewport.width,
          rect.height + 800 - viewport.height,
        );
      }
      expect(await observedRun<unknown>("return false;")).toBe(false);
      expect(await observedRun<unknown>("return true;")).toBe(true);
      expect(
        await observedRun<unknown>("return { no: false, yes: true };"),
      ).toStrictEqual({ no: false, yes: true });
      await wd.until("1280 by 800 CSS viewport", async () => {
        const viewport = await observedRun<{
          width: number;
          height: number;
          matches: boolean;
        }>(
          "const width = innerWidth; const height = innerHeight; return { width, height, matches: width === 1280 && height === 800 };",
        );
        expect(typeof viewport.width).toBe("number");
        expect(typeof viewport.height).toBe("number");
        expect(viewport.matches).toBe(
          viewport.width === 1280 && viewport.height === 800,
        );
        const matches = await observedRun<boolean>(
          "return innerWidth === 1280 && innerHeight === 800;",
        );
        return matches ? true : null;
      });
      evidence.beforeGraphTab = await navigationDOM();
      save();
      // The main toolbar opens the feature without depending on sidebar placement.
      await click('button[aria-label="Open the graph"]');
      evidence.afterGraphTab = await navigationDOM();
      save();
      await wd.until("illustrative renderer ready", async () => {
        return (await wd.run<boolean>(
          `const root = document.querySelector(arguments[0]);
        return !!root && root.textContent.includes('Illustrative six-node example. Not corpus or board evidence. No recorded times.')
          && [...root.querySelectorAll('[role="status"]')].some(status => status.textContent === 'Renderer ready')
          && !!root.querySelector('[data-testid="cosmos-graph"] canvas');`,
          ROOT,
        ))
          ? true
          : null;
      });
      const split = await wd.run<{
        selector: string;
        graphFirst: boolean;
        panels: string[];
      }>(
        `const root = document.querySelector(arguments[0]);
      const panel = root?.closest('[data-panel]');
      const group = panel?.parentElement;
      if (!panel || !group?.hasAttribute('data-group')) throw new Error('graph main panel absent');
      const panels = [...group.children].filter(e => e.hasAttribute('data-panel'));
      if (panels.length !== 2 || !panels.some(e => e.id === 'main-tabs'))
        throw new Error('expected graph and tab stack only; cannot claim widest width');
      const separators = [...group.children].filter(e => e.matches('[role="separator"][data-separator]'));
      if (separators.length !== 1) throw new Error('expected one main separator');
      const separator = separators[0];
      if (separator.tabIndex !== 0 || separator.getAttribute('aria-disabled') === 'true')
        throw new Error('main separator is not keyboard reachable');
      return { selector: '#' + CSS.escape(separator.id), graphFirst: panels[0] === panel, panels: panels.map(e => e.id) };`,
        ROOT,
      );
      async function splitState() {
        return observedRun<{
          group: Bounds;
          graph: Bounds;
          tabs: Bounds;
          separator: Bounds;
          value: string | null;
          min: string | null;
          max: string | null;
          focused: boolean;
          focusEvidence: unknown;
          keyEvents: {
            key: string;
            isTrusted: boolean;
            targetIsOriginal: boolean;
            originalFocused: boolean;
          }[];
          omittedKeyEvents: number;
        }>(
          `${focusSnapshot}
        const separator = document.querySelector(arguments[0]);
        const group = separator.parentElement;
        const box = e => { const b = e.getBoundingClientRect(); return { x: b.x, y: b.y, width: b.width, height: b.height }; };
        return { group: box(group), graph: box(document.querySelector(arguments[2]).closest('[data-panel]')),
          tabs: box(group.querySelector('#main-tabs')), separator: box(separator),
          value: separator.getAttribute('aria-valuenow'), min: separator.getAttribute('aria-valuemin'), max: separator.getAttribute('aria-valuemax'),
          focused: document.activeElement === separator, focusEvidence: snapshot(),
          keyEvents: window[arguments[1]]?.events ?? [],
          omittedKeyEvents: window[arguments[1]]?.omittedEvents ?? 0 };`,
          split.selector,
          probeKey,
          ROOT,
        );
      }
      // Home/End exercise the installed separator's constraints, not a test-only layout.
      const extremes: Record<
        string,
        Awaited<ReturnType<typeof splitState>>
      > = {};
      const nativeKeys = {
        Home: { chars: "", key_code: 0x73 },
        End: { chars: "", key_code: 0x77 },
      } as const;
      async function nativeBoundKey(name: keyof typeof nativeKeys) {
        const beforeKey = await splitState();
        expect(beforeKey.focused).toBe(true);
        const report = await wd.nativeInput(
          path.join(SHOTS!, "graph-inspection-native-key.json"),
          {
            kind: "key",
            ...nativeKeys[name],
            window: "main",
          },
        );
        const afterKey = await splitState();
        evidence.nativeKeys ??= [];
        (evidence.nativeKeys as unknown[]).push({
          name,
          report,
          before: beforeKey,
          after: afterKey,
        });
        save();
        const events = afterKey.keyEvents.slice(beforeKey.keyEvents.length);
        expect(afterKey.omittedKeyEvents).toBe(0);
        expect(
          events.some(
            (event) =>
              event.key === name &&
              event.isTrusted &&
              event.targetIsOriginal &&
              event.originalFocused,
          ),
        ).toBe(true);
        expect(afterKey.focused).toBe(true);
      }
      for (const name of ["Home", "End"] as const) {
        const focus = await observedRun<{
          before: unknown;
          immediate: { focused: boolean };
        }>(
          `${focusSnapshot}
        const node = document.querySelector(arguments[0]);
        let probe = window[arguments[1]];
        if (!probe) {
          probe = { node, events: [], omittedEvents: 0 };
          probe.listener = event => {
            if (event.key !== 'Home' && event.key !== 'End') return;
            if (probe.events.length >= 12) { probe.omittedEvents++; return; }
            probe.events.push({ key: event.key, isTrusted: event.isTrusted,
              targetIsOriginal: event.target === probe.node,
              originalFocused: document.activeElement === probe.node });
          };
          window[arguments[1]] = probe;
          document.addEventListener('keydown', probe.listener, true);
        }
        const before = snapshot();
        node.focus({ preventScroll: true });
        return { before, immediate: snapshot() };`,
          split.selector,
          probeKey,
        );
        const nextRequest = await splitState();
        evidence.focusAttempts ??= [];
        (evidence.focusAttempts as unknown[]).push({
          name,
          ...focus,
          nextRequest,
        });
        save();
        expect(focus.immediate.focused).toBe(true);
        expect(nextRequest.focused).toBe(true);
        await nativeBoundKey(name);
        extremes[name] = await wd.until(
          `${name} main separator bound`,
          async () => {
            const current = await splitState();
            const target = name === "Home" ? current.min : current.max;
            return target !== null &&
              current.value !== null &&
              Math.abs(Number(current.value) - Number(target)) < 0.1
              ? current
              : null;
          },
        );
      }
      await nativeBoundKey(split.graphFirst ? "End" : "Home");
      const wide = await wd.until(
        "widest supported graph and retained quarter-width tabs",
        async () => {
          const current = await splitState();
          const available = current.graph.width + current.tabs.width;
          return Math.abs(current.graph.width / available - 0.75) < 0.002 &&
            Math.abs(current.tabs.width / available - 0.25) < 0.002
            ? current
            : null;
        },
      );
      expect(extremes.Home.graph.width).not.toBe(extremes.End.graph.width);
      evidence.widthProof = {
        split,
        extremes,
        wide,
        claim:
          "Widest supported graph panel: 75% of panel space; tabs retain 25%. Not full viewport width.",
      };
      save();
      await click(`${ROOT} details summary`);
      expect(
        await wd.run<number>(
          "return document.querySelector(arguments[0]).querySelectorAll('details button').length;",
          ROOT,
        ),
      ).toBe(6);
      await wd.run(
        `const button = [...document.querySelector(arguments[0]).querySelectorAll('details button')]
      .find(e => e.textContent.trim() === 'Child work order: Build node inspection pair');
      if (!button) throw new Error('fixture work node absent'); button.click();`,
        ROOT,
      );
      await click(`${ROOT} details summary`);
      await click(
        `${ROOT} [aria-label="Inspection layout"] button:first-child`,
      );
      const before = await state();
      expect(before.layout).toBe("rail");
      expect(before.heading).toBe("Build node inspection pair");
      expect(before.selected).toEqual([
        "Child work order: Build node inspection pair",
      ]);
      expect(before.canvas?.width).toBeGreaterThan(0);
      expect(before.canvas?.height).toBeGreaterThan(0);
      expect(before.camera).not.toBeNull();
      const camera = before.camera as { x: number; y: number; k: number };
      expect([camera.x, camera.y, camera.k].every(Number.isFinite)).toBe(true);
      expect(camera.k).toBeGreaterThan(0);
      evidence.cameraObservation = "comparison-only settled camera observer";
      for (const [layout, button] of [
        ["rail", "first-child"],
        ["tray", "last-child"],
      ] as const) {
        if (layout === "tray")
          await click(
            `${ROOT} [aria-label="Inspection layout"] button:${button}`,
          );
        await wd.until(`${layout} inspection`, async () =>
          (await state()).layout === layout ? true : null,
        );
        const current = await state();
        expect(current.viewport.width).toBe(1280);
        expect(current.viewport.height).toBe(800);
        expect(current.heading).toBe(before.heading);
        expect(current.selected).toEqual(before.selected);
        expect(current.canvas).toEqual(before.canvas);
        expect(current.root).toEqual(before.root);
        expect(current.content).toBe(before.content);
        expect(current.camera).toEqual(before.camera);
        expect(current.root).not.toBeNull();
        expect(current.inspector).not.toBeNull();
        expect(current.visibleCanvas).not.toBeNull();
        expect(current.root!.width).toBeGreaterThan(0);
        expect(current.root!.width).toBeLessThanOrEqual(wide.graph.width + 1);
        expect(current.canvas!.width).toBeCloseTo(current.root!.width, 0);
        expect(current.uncoveredArea).toBeGreaterThan(0);
        const reachability = await wd.run<{
          viewportIntersection: { width: number; height: number };
          controls: {
            text: string;
            tabIndex: number;
            currentlyReachable: boolean;
          }[];
        }>(
          `const root = document.querySelector(arguments[0]);
        const inspector = root.querySelector('section[aria-label="Node inspection"]');
        const rect = inspector.getBoundingClientRect();
        const controls = [...inspector.querySelectorAll('button, select, summary')]
          .filter(e => e.getClientRects().length > 0);
        return { scrollHeight: inspector.scrollHeight, clientHeight: inspector.clientHeight,
          viewportIntersection: { width: Math.max(0, Math.min(rect.right, innerWidth) - Math.max(rect.left, 0)),
            height: Math.max(0, Math.min(rect.bottom, innerHeight) - Math.max(rect.top, 0)) },
          controls: controls.map(e => {
            const b = e.getBoundingClientRect();
            const x = Math.max(0, rect.left, b.left) + Math.min(b.width, rect.width) / 2;
            const y = Math.max(0, rect.top, b.top) + Math.min(b.height, rect.height) / 2;
            const hit = document.elementFromPoint(x, y);
            return { text: e.textContent.trim(), tabIndex: e.tabIndex,
              bounds: { x: b.x, y: b.y, width: b.width, height: b.height },
              currentlyReachable: x < innerWidth && y < Math.min(innerHeight, rect.bottom) && (hit === e || e.contains(hit)) };
          }) };`,
          ROOT,
        );
        expect(reachability.viewportIntersection.width).toBeGreaterThan(0);
        expect(reachability.viewportIntersection.height).toBeGreaterThan(0);
        expect(
          reachability.controls.some(
            (control) =>
              control.text === "Clear selection" &&
              control.currentlyReachable &&
              control.tabIndex >= 0,
          ),
        ).toBe(true);
        const inspectorControl = `${ROOT} section[aria-label="Node inspection"] select`;
        await wd.run(
          `document.querySelector(arguments[0]).focus({ preventScroll: true });`,
          inspectorControl,
        );
        expect(
          await wd.run<boolean>(
            `return document.activeElement === document.querySelector(arguments[0]);`,
            inspectorControl,
          ),
        ).toBe(true);
        const retainedSplit = await splitState();
        expect(retainedSplit.graph).toEqual(wide.graph);
        expect(retainedSplit.tabs).toEqual(wide.tabs);
        evidence[layout] = {
          ...current,
          reachability,
          inspectorControlFocused: true,
        };
        save();
        const layoutControl = `${ROOT} [aria-label="Inspection layout"] button:${button}`;
        await wd.run(
          `document.querySelector(arguments[0]).focus({ preventScroll: true });`,
          layoutControl,
        );
        expect(
          await wd.run<boolean>(
            `return document.activeElement === document.querySelector(arguments[0]);`,
            layoutControl,
          ),
        ).toBe(true);
        expect(
          await wd.run<boolean>(
            `return document.querySelector(arguments[0]).querySelector('[aria-label="Inspection layout"] button:${button}').getAttribute('aria-pressed') === 'true';`,
            ROOT,
          ),
        ).toBe(true);
        const png = await wd.screenshot();
        expect([...png.subarray(0, 8)]).toEqual([
          137, 80, 78, 71, 13, 10, 26, 10,
        ]);
        writeFileSync(path.join(SHOTS, `desktop-1280-wide-${layout}.png`), png);
        evidence[layout] = {
          ...current,
          reachability,
          inspectorControlFocused: true,
          fixtureLabel: FIXTURE_LABEL,
          window: await wd.size(),
          png: { width: png.readUInt32BE(16), height: png.readUInt32BE(20) },
        };
        save();
      }
    } catch (error) {
      failed = true;
      evidence.firstFailure = errorDetails(error);
      try {
        save();
      } catch (writeError) {
        console.error("evidence write failed", writeError);
      }
      try {
        evidence.failureDOM = await navigationDOM();
      } catch (diagnosticError) {
        evidence.failureDOMError = errorDetails(diagnosticError);
      }
      try {
        const png = await wd.screenshot();
        const screenshot = path.join(SHOTS, "graph-inspection-failure.png");
        writeFileSync(screenshot, png);
        evidence.failureScreenshot = screenshot;
      } catch (screenshotError) {
        evidence.failureScreenshotError = errorDetails(screenshotError);
      }
      try {
        save();
      } catch (writeError) {
        console.error("evidence write failed", writeError);
      }
      throw error;
    } finally {
      try {
        await wd.run(
          `const probe = window[arguments[0]];
        if (probe) document.removeEventListener('keydown', probe.listener, true);
        delete window[arguments[0]];`,
          probeKey,
        );
      } catch (cleanupError) {
        evidence.focusProbeCleanupError = errorDetails(cleanupError);
        if (!failed) {
          cleanupFailure = cleanupError;
          failed = true;
          evidence.firstFailure = errorDetails(cleanupError);
        }
        console.error("focus probe cleanup failed", cleanupError);
      }
      try {
        await wd.close();
      } catch (closeError) {
        evidence.cleanupError = errorDetails(closeError);
        if (!failed) {
          cleanupFailure = closeError;
          failed = true;
          evidence.firstFailure = errorDetails(closeError);
        } else {
          console.error(
            "session cleanup failed after the first failure",
            closeError,
          );
        }
      }
      try {
        save();
      } catch (writeError) {
        if (!failed) {
          cleanupFailure = writeError;
          failed = true;
        } else {
          console.error(
            "evidence write failed after the first failure",
            writeError,
          );
        }
      }
    }
    if (failed && cleanupFailure !== undefined) throw cleanupFailure;
  },
  180_000,
);
