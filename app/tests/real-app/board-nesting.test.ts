import { mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { workResults, workWrite } from "../e2e/work-writes";
import { compactLayout, type Rect } from "./compact-layout";
import { WebDriver } from "./webdriver";

const DRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const DATA = process.env.HYLLA_REALAPP_DATA_DIR;
const CLI = process.env.HYLLA_REALAPP_CLI;
const SHOTS =
  process.env.HYLLA_REALAPP_SHOT_DIR ?? process.env.HYLLA_REALAPP_SHOTS;
/**
 * The open button's least width in a compact row, in CSS px: about fourteen
 * characters, as many as the mockup's one-line rows show before the cut.
 * Wider would push the state chip off the title's line at the board's
 * column width.
 */
const READABLE_TITLE = 112;
/** AppKit's virtual key for Space. */
const KVK_SPACE = 49;
/** Where the app writes AppKit's report on a native key. */
const NATIVE_REPORT = path.join(
  tmpdir(),
  `hylla-nesting-native-${process.pid}.json`,
);
/** The expand button's touch target and the gap after it, in CSS px. */
const EXPAND_BUTTON = 48;
/**
 * A compact row's width on a 320 px screen. From there up, a shipped kind,
 * a question mark and a draft mark fit beside the state in two lines (the
 * browser spec proves it). A narrower pane wraps the state onto a third
 * line, whole, rather than cutting it or pushing the column off the pane.
 */
const TWO_LINE_ROW = 244;
const linesFor = (row: Rect, shipped = true) =>
  shipped && row.right - row.left >= TWO_LINE_ROW ? 2 : 3;

describe.skipIf(!DRIVER || !DATA || !CLI)(
  "nested cards on the real desktop",
  () => {
    let wd: WebDriver;
    const stamp = Date.now().toString(36);
    const ids: Record<string, string> = {};

    beforeAll(async () => {
      process.env.HYLLA_WORK_DB = path.join(DATA as string, "work.db");
      process.env.HYLLA_E2E_HYLLA_BIN = CLI;
      wd = await WebDriver.open(DRIVER as string);
      await wd.until("the IPC bridge", async () =>
        (await wd.run<boolean>(
          "return typeof window.__TAURI_INTERNALS__?.invoke === 'function'",
        ))
          ? true
          : null,
      );
      for (const [key, parent, column] of [
        ["parent", null, "running"],
        ["child", "parent", "ready"],
        ["grandchild", "child", "blocked"],
      ] as const) {
        const [result] = workResults([
          [
            "hylla_card_create",
            {
              card_id: `nested-${key}-${stamp}`,
              author: "realapp-orchestrator",
              column,
              title: `Nested ${key} ${stamp}`,
              body: "Owned fresh-data nested-card regression.",
              ...(parent
                ? { parent_card_id: `nested-${parent}-${stamp}` }
                : {}),
            },
          ],
        ]);
        expect(result.isError, JSON.stringify(result)).not.toBe(true);
        const made = result.structuredContent as
          | { node_id: string }
          | undefined;
        if (made === undefined) throw new Error(JSON.stringify(result));
        ids[key] = made.node_id;
      }
      workWrite("hylla_question_ask", {
        card_id: `nested-child-${stamp}`,
        author: "realapp-orchestrator",
        title: "Which build?",
        body: "Keep this question visible when its parent folds.",
      });
      const board = await wd.invoke("hylla_kanban_board");
      expect("ok" in board, JSON.stringify(board)).toBe(true);
      if (!("ok" in board)) throw new Error(JSON.stringify(board));
      const child = (
        board.ok as { free_cards: { id: string; version: string }[] }
      ).free_cards.find((card) => card.id === ids.child);
      if (child === undefined) throw new Error(JSON.stringify(board.ok));
      const styled = await wd.invoke("hylla_card_style", {
        request: {
          card_id: ids.child,
          card_version: child.version,
          kind: "note",
        },
      });
      expect("ok" in styled, JSON.stringify(styled)).toBe(true);
      await wd.setSize(800, 900);
      await wd.click(await wd.hyllaTab("Board"));
      await wd.until("the parent tile", () =>
        wd.find(`[data-board-tile="${ids.parent}"]`),
      );
      await wd.until("the child's saved kind reaches the board", () =>
        wd.find(`[data-sub-card-row="${ids.child}"] [data-card-kind-colour]`),
      );
      const narrow = await wd.run<{
        title: number;
        titleRight: number;
        state: number;
        line: number;
        rowRight: number;
      }>(
        `const row = document.querySelector(arguments[0]);
        const open = row.querySelector('[data-sub-card-id]').getBoundingClientRect();
        const line = row.querySelector('[data-card-header] > div').getBoundingClientRect();
        return { title: open.width, titleRight: open.right,
          state: row.querySelector('select').getBoundingClientRect().width,
          line: line.width, rowRight: row.getBoundingClientRect().right };`,
        `[data-sub-card-row="${ids.child}"]`,
      );
      // In a pane too narrow for the usual floor, the title takes its whole
      // line beside the expand button, and never reaches past its row.
      expect(narrow.title, JSON.stringify(narrow)).toBeGreaterThanOrEqual(
        Math.min(READABLE_TITLE, narrow.line - EXPAND_BUTTON),
      );
      expect(narrow.titleRight, JSON.stringify(narrow)).toBeLessThanOrEqual(
        narrow.rowRight,
      );
      expect(narrow.state, JSON.stringify(narrow)).toBeGreaterThanOrEqual(72);
      await wd.setSize(1280, 900);
    }, 120_000);

    afterAll(async () => {
      if (wd) await wd.close();
    });

    it("retains immediate children, question attention and declared colours in both themes", async () => {
      const tile = `[data-board-tile="${ids.parent}"]`;
      const row = `[data-sub-card-row="${ids.child}"]`;
      expect(await wd.find(`${tile} ${row}`)).not.toBeNull();
      expect(
        await wd.find(`[data-sub-card-row="${ids.grandchild}"]`),
      ).toBeNull();
      for (const mode of ["light", "dark"] as const) {
        const sent = await wd.invoke("plugin:event|emit", {
          event: "hylla://prefs-changed",
          payload: { key: "theme", value: mode },
        });
        expect("ok" in sent, JSON.stringify(sent)).toBe(true);
        await wd.until(`the ${mode} theme`, async () =>
          (await wd.run<boolean>(
            "return document.documentElement.classList.contains(arguments[0])",
            mode,
          ))
            ? true
            : null,
        );
        const colour = await wd.run<{
          actual: string;
          declared: string;
          token: string;
          state: string;
        }>(
          `const row = document.querySelector(arguments[0]);
         const probe = document.createElement('span');
         probe.style.color = 'var(--board-colour-blue)'; row.append(probe);
         const declared = getComputedStyle(probe).color; probe.remove();
         return { actual: getComputedStyle(row).borderLeftColor, declared,
           token: getComputedStyle(document.documentElement).getPropertyValue('--board-colour-blue').trim(),
           state: row.querySelector('select').selectedOptions[0].textContent };`,
          row,
        );
        expect(
          await wd.run<string>(
            "return getComputedStyle(document.documentElement).colorScheme",
          ),
        ).toBe(mode);
        expect(colour.state).toBe("Ready");
        expect(colour.token).not.toBe("");
        expect(colour.actual).toBe(colour.declared);
        expect(await wd.find(`${row} [data-card-kind-colour]`)).not.toBeNull();
        await wd.run(
          "document.querySelector(arguments[0]).scrollIntoView({ block: 'center', inline: 'center' });",
          row,
        );
        await wd.until(
          "the child settles inside the visible board",
          async () =>
            (await wd.run<boolean>(
              `const r = document.querySelector(arguments[0]).getBoundingClientRect(); return r.left >= 0 && r.right <= innerWidth && r.top >= 0 && r.bottom <= innerHeight;`,
              row,
            ))
              ? true
              : null,
        );
        const framed = await wd.run<{
          left: number;
          right: number;
          top: number;
          bottom: number;
          width: number;
          height: number;
        }>(
          `const row = document.querySelector(arguments[0]);
         row.scrollIntoView({ block: 'center', inline: 'center' });
         const r = row.getBoundingClientRect();
         return { left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: innerWidth, height: innerHeight };`,
          row,
        );
        expect(
          framed.left >= 0 &&
            framed.right <= framed.width &&
            framed.top >= 0 &&
            framed.bottom <= framed.height,
          JSON.stringify(framed),
        ).toBe(true);
        const widths = await wd.run<{
          title: number;
          state: number;
          height: number;
          line: number;
        }>(
          `const row = document.querySelector(arguments[0]);
         return { title: row.querySelector('[data-sub-card-id]').getBoundingClientRect().width,
           state: row.querySelector('select').getBoundingClientRect().width,
           height: row.getBoundingClientRect().height,
           line: row.querySelector('[data-card-header] > div').getBoundingClientRect().width };`,
          row,
        );
        if (SHOTS) {
          mkdirSync(SHOTS, { recursive: true });
          writeFileSync(
            path.join(SHOTS, `nested-${mode}.png`),
            await wd.screenshot(),
          );
        }
        expect(widths.title, JSON.stringify(widths)).toBeGreaterThanOrEqual(
          Math.min(READABLE_TITLE, widths.line - EXPAND_BUTTON),
        );
        expect(widths.state, JSON.stringify(widths)).toBeGreaterThanOrEqual(72);
        const contained = await wd.run<boolean>(
          `const row = document.querySelector(arguments[0]);
           const bounds = row.getBoundingClientRect();
           return Array.from(row.querySelectorAll('[data-sub-card-id], select, [data-card-kind-colour]')).every(control => {
             const r = control.getBoundingClientRect();
             return r.left >= bounds.left && r.right <= bounds.right && r.top >= bounds.top && r.bottom <= bounds.bottom;
           });`,
          row,
        );
        expect(contained, JSON.stringify(widths)).toBe(true);
        // Wrapping preserves readable identity and touch targets; two rows keep compact cards bounded.
        const geometry = await wd.run<{
          bounds: Rect;
          controls: Rect[];
          rowHeight: number;
          gap: number;
          padding: number;
        }>(
          `const row = document.querySelector(arguments[0]);
           const box = element => { const r = element.getBoundingClientRect();
             return {left:r.left, right:r.right, top:r.top, bottom:r.bottom}; };
           const header = row.querySelector('[data-card-header] > div');
           const styles = getComputedStyle(row);
           const probe = document.createElement('span');
           probe.style.cssText = 'position:absolute;height:var(--touch-target);width:0';
           row.append(probe);
           const rowHeight = probe.getBoundingClientRect().height + 2 * parseFloat(getComputedStyle(header.querySelector('select').parentElement.parentElement).borderTopWidth);
           probe.remove();
           return { bounds:box(row),
             controls:Array.from(header.querySelectorAll('button, select, [data-card-kind-colour], [data-sub-card-attention]')).map(box),
             rowHeight,
             gap:parseFloat(getComputedStyle(header).rowGap),
             padding:parseFloat(styles.paddingTop)+parseFloat(styles.paddingBottom)+parseFloat(styles.borderTopWidth)+parseFloat(styles.borderBottomWidth) };`,
          row,
        );
        const lines = linesFor(geometry.bounds);
        const compact = compactLayout(
          geometry.bounds,
          geometry.controls,
          geometry.rowHeight,
          geometry.gap,
          geometry.padding,
          lines,
        );
        console.info(
          `Compact nested row (${mode}): ${JSON.stringify({ geometry, compact, lines })}`,
        );
        expect(geometry.controls.length).toBeGreaterThanOrEqual(5);
        expect(compact.rows, JSON.stringify(geometry)).toBeLessThanOrEqual(
          lines,
        );
        expect(compact.overlap, JSON.stringify(geometry)).toBe(false);
        expect(compact.contained, JSON.stringify(geometry)).toBe(true);
        expect(compact.bounded, JSON.stringify(geometry)).toBe(true);
      }
      const fold = await wd.find(`${tile} > button[aria-expanded]`);
      expect(fold).not.toBeNull();
      await wd.click(fold as string);
      expect(
        await wd.find(`${tile} ${row} [data-sub-card-attention]`),
      ).not.toBeNull();
      // The screen reader's words, not only the short visible mark.
      expect(
        await wd.run<string>(
          "return document.querySelector(arguments[0]).textContent",
          `${row} [data-sub-card-attention] .sr-only`,
        ),
      ).toBe("1 open question");
      const separate = await wd.find(
        '[data-testid="kanban-sub-cards-separate"]',
      );
      expect(separate).not.toBeNull();
      await wd.run(
        "document.querySelector(arguments[0]).focus()",
        '[data-testid="kanban-sub-cards-separate"]',
      );
      expect(
        await wd.run<boolean>(
          "return document.activeElement === document.querySelector(arguments[0])",
          '[data-testid="kanban-sub-cards-separate"]',
        ),
      ).toBe(true);
      // A real Space, through AppKit: the driver's own keys are page events,
      // and a page event never presses a focused button.
      const space = () =>
        wd.nativeInput(NATIVE_REPORT, {
          kind: "key",
          chars: " ",
          key_code: KVK_SPACE,
          window: "main",
        });
      await space();
      const switchState = () =>
        wd.run<unknown>(
          `const box = document.querySelector(arguments[0]);
          return { state: box?.getAttribute('data-state'), checked: box?.getAttribute('aria-checked'),
            disabled: box?.hasAttribute('disabled'), active: document.activeElement?.outerHTML.slice(0, 120),
            alerts: Array.from(document.querySelectorAll('[role="alert"]')).map(a => a.textContent) };`,
          '[data-testid="kanban-sub-cards-separate"]',
        );
      try {
        await wd.until("the additive child tile", () =>
          wd.find(`[data-board-card-id="${ids.child}"]`),
        );
      } catch (error) {
        throw new Error(
          `${error}; switch: ${JSON.stringify(await switchState())}`,
        );
      }
      expect(await wd.find(`${tile} ${row}`)).not.toBeNull();
      expect(
        await wd.run<boolean>(
          "return document.activeElement === document.querySelector(arguments[0])",
          '[data-testid="kanban-sub-cards-separate"]',
        ),
      ).toBe(true);
      await space();
      await wd.until("the child tile removed but its row retained", async () =>
        (await wd.find(`[data-board-card-id="${ids.child}"]`)) === null &&
        (await wd.find(`${tile} ${row}`)) !== null
          ? true
          : null,
      );
      const openChild = await wd.find(
        `${tile} [data-sub-card-id="${ids.child}"]`,
      );
      expect(openChild).not.toBeNull();
      await wd.click(openChild as string);
      await wd.until("the child's immediate child", () =>
        wd.find(`[data-sub-card-row="${ids.grandchild}"]`),
      );
      expect(await wd.find('nav[aria-label="Card breadcrumb"]')).not.toBeNull();
      expect(
        await wd.run<string>(
          "return document.querySelector('nav[aria-label=\"Card breadcrumb\"]').textContent",
        ),
      ).toContain(`Nested parent ${stamp}`);
      // Dozens of WebDriver round trips over two themes, as board.test.ts
      // budgets its own.
    }, 120_000);

    it("bounds compact headers across representative row widths", async () => {
      await wd.setSize(1280, 900);
      const back = await wd.find('[data-testid="kanban-card-back"]');
      if (back) await wd.click(back);
      await wd.until("the compact child for the width probe", () =>
        wd.find(`[data-sub-card-row="${ids.child}"]`),
      );
      const row = `[data-sub-card-row="${ids.child}"]`;
      for (const width of [290, 336, 480, 960]) {
        for (const title of [
          "Child",
          "A long nested card title with enough words to require a readable route",
        ]) {
          for (const kind of ["Note", "Needs detailed review"]) {
            const geometry = await wd.run<{
              bounds: Rect;
              controls: Rect[];
              rowHeight: number;
              gap: number;
              padding: number;
              attentionFits: boolean;
              kindFits: boolean;
            }>(
              `const source = document.querySelector(arguments[0]);
              if (!source) throw new Error('Missing real nested row');
              const copy = source.cloneNode(true);
              copy.style.cssText += ';position:fixed;left:0;top:0;width:'+arguments[1]+'px;z-index:9999';
              copy.querySelector('[data-sub-card-id]').textContent=arguments[2];
              copy.querySelector('[data-card-kind-colour]').textContent=arguments[3];
              const select=copy.querySelector('select');
              const longState=Array.from(select.options).find(option => option.textContent === 'Waiting on you');
              if (!longState) throw new Error('Missing declared long state');
              select.value=longState.value;
              select.previousElementSibling.textContent='Waiting on you';
              const attention=copy.querySelector('[data-sub-card-attention]');
              attention.textContent='1 open · Draft';
              document.body.append(copy);
              try {
                const box = e => { const r=e.getBoundingClientRect(); return {left:r.left,right:r.right,top:r.top,bottom:r.bottom}; };
                const header=copy.querySelector('[data-card-header] > div');
                const styles=getComputedStyle(copy);
                const probe=document.createElement('span');
                probe.style.cssText='position:absolute;height:var(--touch-target);width:0';
                copy.append(probe);
                return {bounds:box(copy), controls:Array.from(header.querySelectorAll('button, select, [data-card-kind-colour], [data-sub-card-attention]')).map(box),
                  attentionFits:attention.scrollWidth <= attention.clientWidth,
                  kindFits:copy.querySelector('[data-card-kind-colour]').scrollWidth <= copy.querySelector('[data-card-kind-colour]').clientWidth,
                  rowHeight:probe.getBoundingClientRect().height + 2 * parseFloat(getComputedStyle(select.parentElement.parentElement).borderTopWidth),gap:parseFloat(getComputedStyle(header).rowGap),
                  padding:parseFloat(styles.paddingTop)+parseFloat(styles.paddingBottom)+parseFloat(styles.borderTopWidth)+parseFloat(styles.borderBottomWidth)};
              } finally {copy.remove();}`,
              row,
              width,
              title,
              kind,
            );
            // A kind a person declares may be long; only the shipped one is
            // held to two lines.
            const lines = linesFor(geometry.bounds, kind === "Note");
            const layout = compactLayout(
              geometry.bounds,
              geometry.controls,
              geometry.rowHeight,
              geometry.gap,
              geometry.padding,
              lines,
            );
            const detail = JSON.stringify({
              width,
              title,
              kind,
              geometry,
              layout,
              lines,
            });
            expect(geometry.controls.length, detail).toBeGreaterThanOrEqual(5);
            expect(layout.rows, detail).toBeLessThanOrEqual(lines);
            if (width === 960) expect(layout.rows, detail).toBe(1);
            expect(layout.contained, detail).toBe(true);
            expect(layout.overlap, detail).toBe(false);
            expect(layout.bounded, detail).toBe(true);
            expect(geometry.attentionFits, detail).toBe(true);
            expect(geometry.kindFits, detail).toBe(true);
          }
        }
      }
    }, 60_000);

    it("keeps the state in the one card bar, narrow and wide, and moves through actions", async ({
      onTestFailed,
    }) => {
      onTestFailed(async () => {
        if (!SHOTS) return;
        mkdirSync(SHOTS, { recursive: true });
        try {
          writeFileSync(
            path.join(SHOTS, "nested-long-state-failure.png"),
            await wd.screenshot(),
          );
        } catch (error) {
          console.error(`Failure screenshot unavailable: ${String(error)}`);
        }
      });
      await wd.setSize(800, 900);
      if (!(await wd.find('nav[aria-label="Card breadcrumb"]'))) {
        const child = await wd.find(`[data-sub-card-id="${ids.child}"]`);
        expect(child).not.toBeNull();
        await wd.click(child as string);
        await wd.until("the opened child breadcrumb", () =>
          wd.find('nav[aria-label="Card breadcrumb"]'),
        );
      }
      const detail = '[data-testid="kanban-card-detail"]';
      const geometry = () =>
        wd.run<{
          container: Rect;
          bar: Rect;
          display: string;
          head: string | null;
          state: string | null;
          stateVisible: boolean;
          shortShown: boolean;
          controls: Rect[];
          selectWidth: number;
          selectRequired: number;
          selected: string | null;
          sizer: string | null;
          alert: string | null;
          innerWidth: number;
          visibility: string;
          detailCount: number;
          cardId: string | null;
        }>(
          `const detail = document.querySelector(arguments[0]);
        if (!detail) throw new Error('Opened card is missing');
        const bar = detail.querySelector('[data-testid="kanban-card-bar"]');
        const container = bar.parentElement;
        const box = e => { const r=e.getBoundingClientRect(); return {left:r.left,right:r.right,top:r.top,bottom:r.bottom}; };
        const visible = e => !!e && e.getClientRects().length > 0 && e.getBoundingClientRect().width > 0 && getComputedStyle(e).visibility !== 'hidden';
        const short = bar.querySelector('[data-card-state-short]');
        const row = bar.querySelector('[data-card-state-row]');
        const shortShown = visible(short);
        const rowShown = visible(row);
        const select = row?.querySelector('select') ?? null;
        let required = 0;
        if (select) {
          const styles = getComputedStyle(select);
          const text = document.createElement('span');
          text.style.font = styles.font;
          text.style.whiteSpace = 'pre';
          text.textContent = select.selectedOptions[0].textContent;
          document.body.append(text);
          required = text.getBoundingClientRect().width + Math.max(32, parseFloat(styles.paddingLeft) + parseFloat(styles.paddingRight));
          text.remove();
        }
        return {innerWidth,visibility:document.visibilityState,detailCount:document.querySelectorAll(arguments[0]).length,
          cardId:detail.getAttribute('data-card-id'),container:box(container),bar:box(bar),display:getComputedStyle(container).display,
          head:detail.getAttribute('data-card-head'),
          state:shortShown ? short.getAttribute('title') : rowShown ? select?.selectedOptions[0]?.textContent ?? null : null,
          stateVisible:shortShown || rowShown,shortShown,
          controls:Array.from(bar.querySelectorAll('button, select')).filter(visible).map(box),
          selectWidth:select?.getBoundingClientRect().width ?? 0,selectRequired:required,
          selected:select?.selectedOptions[0].textContent ?? null,sizer:select?.previousElementSibling?.textContent ?? null,
          alert:detail.querySelector('[role="alert"], [data-tone="error"]')?.textContent ?? null};`,
          detail,
        );
      const assertNarrow = (
        at: Awaited<ReturnType<typeof geometry>>,
        state: string,
      ) => {
        const evidence = JSON.stringify(at);
        expect(
          at.container.right - at.container.left,
          evidence,
        ).toBeGreaterThan(0);
        expect(
          at.container.right - at.container.left,
          evidence,
        ).toBeLessThanOrEqual(256);
        expect(at.display, evidence).not.toBe("none");
        // Too narrow for the words beside the title: the state's colour and
        // name stay in the one bar (DL-607), and "Move to…" changes it.
        expect(at.state, evidence).toBe(state);
        expect(at.stateVisible, evidence).toBe(true);
        expect(at.shortShown, evidence).toBe(true);
        expect(at.bar.bottom - at.bar.top, evidence).toBeLessThanOrEqual(56);
        expect(at.controls.length, evidence).toBeGreaterThanOrEqual(3);
        for (const control of at.controls) {
          expect(control.left, evidence).toBeGreaterThanOrEqual(at.bar.left);
          expect(control.right, evidence).toBeLessThanOrEqual(at.bar.right);
          expect(control.top, evidence).toBeGreaterThanOrEqual(at.bar.top);
          expect(control.bottom, evidence).toBeLessThanOrEqual(at.bar.bottom);
        }
        expect(at.alert, evidence).toBeNull();
      };
      console.info(
        `Actual card bar before wait: ${JSON.stringify(await geometry())}`,
      );
      await wd.until("the actual narrow card bar", async () => {
        const at = await geometry();
        return at.stateVisible ? at : null;
      });
      assertNarrow(await geometry(), "Ready");
      await wd.run(
        "document.querySelector(arguments[0]).focus()",
        `${detail} [aria-label="Card actions"]`,
      );
      await wd.press("");
      await wd.click(
        await wd.until("Move to… in Card actions", async () => {
          const found = await wd.run<boolean>(
            `const item = [...document.querySelectorAll('[role="menu"] [role^="menuitem"]')].find(e => e.textContent.trim() === 'Move to…');
          item?.setAttribute('data-nesting-move-to', ''); return !!item;`,
          );
          return found ? wd.find("[data-nesting-move-to]") : null;
        }),
      );
      await wd.click(
        await wd.until("Waiting on you in the column list", () =>
          wd.find(
            '[data-testid="kanban-card-move-to"] [data-move-column="waiting_on_human"]',
          ),
        ),
      );
      console.info(
        `Actual card bar after move, before wait: ${JSON.stringify(await geometry())}`,
      );
      await wd.until("the accepted move reaches the narrow bar", async () => {
        const at = await geometry();
        return at.state === "Waiting on you" &&
          at.selected === "Waiting on you" &&
          !(await wd.find('[data-testid="kanban-card-move-to"]'))
          ? at
          : null;
      });
      assertNarrow(await geometry(), "Waiting on you");
      const board = await wd.invoke("hylla_kanban_board");
      expect("ok" in board, JSON.stringify(board)).toBe(true);
      if (!("ok" in board)) throw new Error(JSON.stringify(board));
      const saved = (
        board.ok as { free_cards: { id: string; column: string }[] }
      ).free_cards.find((card) => card.id === ids.child);
      expect(saved?.column, JSON.stringify(board)).toBe("waiting_on_human");

      // A window resize must enlarge the real container, not only an inner header.
      const narrowWidth = (await geometry()).container;
      const narrowValue = await wd.run<string | null>(
        `return document.querySelector(arguments[0]).closest('[data-slot="resizable-panel"]')
          ?.previousElementSibling?.getAttribute('aria-valuenow') ?? null;`,
        detail,
      );
      await wd.setSize(1920, 900);
      // A key on the separator acts on the layout the group last measured:
      // pressed before the group has laid the new window out, it moves
      // nothing. A person's key comes after the window has settled.
      await wd.until("the panels laid out for the wider window", async () =>
        (await wd.run<boolean>(
          `const handle = document.querySelector(arguments[0]).closest('[data-slot="resizable-panel"]')
            ?.previousElementSibling;
          const group = handle?.parentElement;
          const now = handle?.getAttribute('aria-valuenow') ?? null;
          return innerWidth === 1920 && !!group && group.getBoundingClientRect().width > 1500
            && now !== null && now !== arguments[1];`,
          detail,
          narrowValue,
        ))
          ? true
          : null,
      );
      const resizeHandle = await wd.run<string>(
        `const detail = document.querySelector(arguments[0]);
        const panel = detail.closest('[data-slot="resizable-panel"]');
        const handle = panel?.previousElementSibling;
        if (!handle?.matches('[role="separator"]')) throw new Error('Trailing sidebar separator is missing');
        handle.setAttribute('data-nesting-sidebar-resize', '');
        window.__nestingResizeKeys = [];
        handle.addEventListener('keydown', event => {
          if (event.key === 'Home') window.__nestingResizeKeys.push({key:event.key,trusted:event.isTrusted,
            focused:document.activeElement === handle,value:handle.getAttribute('aria-valuenow')});
        });
        handle.focus();
        if (document.activeElement !== handle) throw new Error('Trailing sidebar separator did not take focus');
        return '[data-nesting-sidebar-resize]';`,
        detail,
      );
      expect(resizeHandle).toBe("[data-nesting-sidebar-resize]");
      // AppKit delivers the named key without activating the test app.
      await wd.nativeInput(
        path.join(
          SHOTS ?? process.env.HYLLA_REALAPP_HOME!,
          "nested-sidebar-home.json",
        ),
        {
          kind: "key",
          chars: "",
          key_code: 0x73,
          window: "main",
        },
      );
      const homeDelivery = await wd.run<{
        events: { key: string; trusted: boolean; focused: boolean }[];
        focused: boolean;
      }>(
        `const handle=document.querySelector('[data-nesting-sidebar-resize]');
        return {events:window.__nestingResizeKeys,focused:document.activeElement === handle,
          value:handle?.getAttribute('aria-valuenow'),min:handle?.getAttribute('aria-valuemin'),
          max:handle?.getAttribute('aria-valuemax'),visibility:document.visibilityState};`,
      );
      console.info("Sidebar Home delivery", homeDelivery);
      expect(
        homeDelivery.events.some(
          (event) => event.key === "Home" && event.trusted && event.focused,
        ),
        JSON.stringify(homeDelivery),
      ).toBe(true);
      expect(homeDelivery.focused, JSON.stringify(homeDelivery)).toBe(true);
      console.info(
        `Actual wider card bar before wait: ${JSON.stringify(await geometry())}`,
      );
      const wide = await wd.until(
        "a genuinely wider card container with its state editor",
        async () => {
          const at = await geometry();
          return at.container.right - at.container.left > 256 &&
            at.selectWidth > 0
            ? at
            : null;
        },
      );
      expect(
        wide.container.right - wide.container.left,
        JSON.stringify(wide),
      ).toBeGreaterThan(narrowWidth.right - narrowWidth.left);
      expect(wide.selected, JSON.stringify(wide)).toBe("Waiting on you");
      expect(wide.sizer, JSON.stringify(wide)).toBe("Waiting on you");
      expect(wide.selectRequired, JSON.stringify(wide)).toBeGreaterThan(32);
      expect(wide.selectWidth, JSON.stringify(wide)).toBeGreaterThanOrEqual(
        wide.selectRequired,
      );
      expect(wide.shortShown, JSON.stringify(wide)).toBe(false);
      expect(
        wide.bar.bottom - wide.bar.top,
        JSON.stringify(wide),
      ).toBeLessThanOrEqual(56);
      for (const control of wide.controls) {
        expect(control.left, JSON.stringify(wide)).toBeGreaterThanOrEqual(
          wide.bar.left,
        );
        expect(control.right, JSON.stringify(wide)).toBeLessThanOrEqual(
          wide.bar.right,
        );
        expect(control.top, JSON.stringify(wide)).toBeGreaterThanOrEqual(
          wide.bar.top,
        );
        expect(control.bottom, JSON.stringify(wide)).toBeLessThanOrEqual(
          wide.bar.bottom,
        );
      }
      expect(wide.alert, JSON.stringify(wide)).toBeNull();
      if (SHOTS) {
        mkdirSync(SHOTS, { recursive: true });
        writeFileSync(
          path.join(SHOTS, "nested-long-state.png"),
          await wd.screenshot(),
        );
      }
      const back = await wd.find('[data-testid="kanban-card-back"]');
      expect(back).not.toBeNull();
      await wd.click(back as string);
      const row = `[data-sub-card-row="${ids.child}"]`;
      await wd.until("the compact child returns", async () =>
        (await wd.run<boolean>(
          "return document.querySelector(arguments[0])?.getBoundingClientRect().width > 0",
          row,
        ))
          ? true
          : null,
      );
      const compact = await wd.run<{
        available: number;
        required: number;
        title: number;
        line: number;
      }>(
        `const row = document.querySelector(arguments[0]);
       const line = row.querySelector('[data-card-header] > div').getBoundingClientRect().width;
       const select = row.querySelector('select');
       const text = document.createElement('span');
       text.style.font = getComputedStyle(select).font;
       text.style.whiteSpace = 'pre';
       text.textContent = select.selectedOptions[0].textContent;
       document.body.append(text);
       const required = text.getBoundingClientRect().width + 32;
       text.remove();
       return { available: select.getBoundingClientRect().width, required, line,
         title: row.querySelector('[data-sub-card-id]').getBoundingClientRect().width };`,
        row,
      );
      expect(compact.available, JSON.stringify(compact)).toBeGreaterThanOrEqual(
        compact.required,
      );
      expect(compact.title, JSON.stringify(compact)).toBeGreaterThanOrEqual(
        Math.min(READABLE_TITLE, compact.line - EXPAND_BUTTON),
      );
    }, 60_000);
  },
);
