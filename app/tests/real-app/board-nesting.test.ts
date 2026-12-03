import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { workResults, workWrite } from "../e2e/work-writes";
import type { Rect } from "./compact-layout";
import { WebDriver } from "./webdriver";

const DRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const DATA = process.env.HYLLA_REALAPP_DATA_DIR;
const CLI = process.env.HYLLA_REALAPP_CLI;
const SHOTS =
  process.env.HYLLA_REALAPP_SHOT_DIR ?? process.env.HYLLA_REALAPP_SHOTS;
/** A board card's tile, found by its open button's card id. */
const tileOf = (id: string) =>
  `[data-board-card-tile]:has([data-board-card-id="${id}"])`;

/*
 * Sub-cards on the real desktop board (developer, card "Board UI Fixes",
 * 2026-11-12): never on the board's columns; a card's details say how many
 * sub-cards sit directly under it; the opened card lists its direct sub-cards
 * only, and a sub-card's own show only inside that sub-card, opened.
 */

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
        ["parent", null, "ready"],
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
      // The parent, the one card of the three on the board, asks a question
      // and carries a kind.
      workWrite("hylla_question_ask", {
        card_id: `nested-parent-${stamp}`,
        author: "realapp-orchestrator",
        title: "Which build?",
        body: "Keep this question visible on the parent's face.",
      });
      const board = await wd.invoke("hylla_kanban_board");
      expect("ok" in board, JSON.stringify(board)).toBe(true);
      if (!("ok" in board)) throw new Error(JSON.stringify(board));
      const parent = (
        board.ok as { free_cards: { id: string; version: string }[] }
      ).free_cards.find((card) => card.id === ids.parent);
      if (parent === undefined) throw new Error(JSON.stringify(board.ok));
      const styled = await wd.invoke("hylla_card_style", {
        request: {
          card_id: ids.parent,
          card_version: parent.version,
          kind: "note",
        },
      });
      expect("ok" in styled, JSON.stringify(styled)).toBe(true);
      await wd.setSize(800, 900);
      await wd.click(await wd.hyllaTab("Board"));
      await wd.until("the parent card", () =>
        wd.find(`[data-board-card-id="${ids.parent}"]`),
      );
      await wd.until("the parent's saved kind reaches the board", () =>
        wd.find(`${tileOf(ids.parent)} [data-card-kind-colour]`),
      );
      const narrow = await wd.run<{
        title: number;
        titleRight: number;
        tile: number;
        tileRight: number;
      }>(
        `const tile = document.querySelector(arguments[0]);
        const open = tile.querySelector('[data-board-card-id]').getBoundingClientRect();
        const box = tile.getBoundingClientRect();
        return { title: open.width, titleRight: open.right,
          tile: box.width, tileRight: box.right };`,
        tileOf(ids.parent),
      );
      // The title takes the tile's whole width, and never reaches past it.
      expect(narrow.title, JSON.stringify(narrow)).toBeGreaterThanOrEqual(
        narrow.tile - 16,
      );
      expect(narrow.titleRight, JSON.stringify(narrow)).toBeLessThanOrEqual(
        narrow.tileRight,
      );
      await wd.setSize(1280, 900);
    }, 120_000);

    afterAll(async () => {
      if (wd) await wd.close();
    });

    it("draws no sub-card on the board; the parent's details count its direct one, with its question and declared colours in both themes", async () => {
      const row = tileOf(ids.parent);
      expect(await wd.find(row)).not.toBeNull();
      // No sub-card, at any level, is drawn on the board's columns.
      for (const id of [ids.child, ids.grandchild])
        expect(
          await wd.find(`[data-column-strip] [data-board-card-id="${id}"]`),
        ).toBeNull();
      expect(
        await wd.find("[data-column-strip] [data-sub-card-row]"),
      ).toBeNull();
      expect(
        await wd.find(`${tileOf(ids.parent)} [data-sub-card-counts]`),
      ).toBeNull();
      const label = await wd.run<string>(
        "return document.querySelector(arguments[0]).getAttribute('aria-label')",
        `[data-board-card-id="${ids.parent}"]`,
      );
      expect(label).toContain(`Nested parent ${stamp}, 1 open question`);
      expect(label).not.toMatch(/sub-card/);
      // Its details, closed until asked for, say its column in words and
      // how many sub-cards sit directly under it: the child, not the
      // grandchild.
      expect(await wd.find(`${row} [data-card-data]`)).toBeNull();
      await wd.click(
        (await wd.find(`${row} [data-card-data-toggle]`)) as string,
      );
      await wd.until("the parent's details", () =>
        wd.find(`${row} [data-card-data-column]`),
      );
      expect(
        await wd.run<string | null>(
          "return document.querySelector(arguments[0])?.textContent ?? null",
          `${row} [data-card-data-sub-cards]`,
        ),
      ).toBe("1");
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
           state: row.querySelector('[data-card-data-column]').textContent };`,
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
          "the parent settles inside the visible board",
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
        if (SHOTS) {
          mkdirSync(SHOTS, { recursive: true });
          writeFileSync(
            path.join(SHOTS, `nested-${mode}.png`),
            await wd.screenshot(),
          );
        }
        // Every part of the tile, its details open, stays inside the tile.
        const contained = await wd.run<{ ok: boolean; out: string[] }>(
          `const tile = document.querySelector(arguments[0]);
           const bounds = tile.getBoundingClientRect();
           const out = Array.from(tile.querySelectorAll('[data-board-card-id], [data-card-data-toggle], [data-card-kind-colour], [data-card-data] dd'))
             .filter(control => {
               const r = control.getBoundingClientRect();
               return !(r.left >= bounds.left && r.right <= bounds.right && r.top >= bounds.top && r.bottom <= bounds.bottom);
             }).map(e => e.outerHTML.slice(0, 120));
           return { ok: out.length === 0, out };`,
          row,
        );
        expect(contained.ok, JSON.stringify(contained)).toBe(true);
      }
      // The opened parent lists its direct sub-card only.
      const openParent = await wd.find(`[data-board-card-id="${ids.parent}"]`);
      expect(openParent).not.toBeNull();
      await wd.click(openParent as string);
      const tree = '[data-testid="kanban-card-sub-cards"]';
      await wd.until("the parent's direct sub-card", () =>
        wd.find(`${tree} [data-sub-card-id="${ids.child}"]`),
      );
      expect(
        await wd.find(`${tree} [data-sub-card-row="${ids.grandchild}"]`),
      ).toBeNull();
      if (SHOTS)
        writeFileSync(
          path.join(SHOTS, "nested-parent-opened.png"),
          await wd.screenshot(),
        );
      // Opened from that list, the child lists its own sub-card.
      await wd.click(
        (await wd.find(`${tree} [data-sub-card-id="${ids.child}"]`)) as string,
      );
      await wd.until("the child's immediate child", () =>
        wd.find(`${tree} [data-sub-card-row="${ids.grandchild}"]`),
      );
      expect(
        await wd.run<number>(
          "return document.querySelectorAll(arguments[0]).length",
          `${tree} [data-sub-card-row]`,
        ),
      ).toBe(1);
      if (SHOTS)
        writeFileSync(
          path.join(SHOTS, "nested-child-opened.png"),
          await wd.screenshot(),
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
      // The child is reached only through its parent's opened card.
      if (!(await wd.find('nav[aria-label="Card breadcrumb"]'))) {
        const parent = await wd.find(`[data-board-card-id="${ids.parent}"]`);
        expect(parent).not.toBeNull();
        await wd.click(parent as string);
        const child = await wd.until("the parent's direct sub-card", () =>
          wd.find(`[data-sub-card-id="${ids.child}"]`),
        );
        await wd.click(child);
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
        // name stay in the one bar, and "Move to…" changes it.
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
      // Back to the parent's opened card, whose list says the column the
      // child moved to.
      await wd.until(
        "the parent's list names the child's new column",
        async () =>
          (await wd.run<boolean>(
            `const open = document.querySelector(arguments[0]);
           return !!open && /, in Waiting on you/.test(open.getAttribute('aria-label') ?? '');`,
            `[data-testid="kanban-card-sub-cards"] [data-sub-card-id="${ids.child}"]`,
          ))
            ? true
            : null,
      );
      await wd.click(
        (await wd.find('[data-testid="kanban-card-back"]')) as string,
      );
      // Back on the board: the parent's tile, its title the tile's whole
      // width, and still no sub-card drawn.
      const row = tileOf(ids.parent);
      await wd.until("the parent's card returns", async () =>
        (await wd.run<boolean>(
          "return document.querySelector(arguments[0])?.getBoundingClientRect().width > 0",
          row,
        ))
          ? true
          : null,
      );
      const at = await wd.run<{
        tile: number;
        title: number;
        select: boolean;
        subCards: number;
      }>(
        `const tile = document.querySelector(arguments[0]);
         return { tile: tile.getBoundingClientRect().width,
           title: tile.querySelector('[data-board-card-id]').getBoundingClientRect().width,
           select: tile.querySelector('select') !== null,
           subCards: document.querySelectorAll(arguments[1]).length };`,
        row,
        `[data-column-strip] [data-board-card-id="${ids.child}"], [data-column-strip] [data-board-card-id="${ids.grandchild}"]`,
      );
      expect(at.subCards, JSON.stringify(at)).toBe(0);
      expect(at.select, JSON.stringify(at)).toBe(false);
      expect(at.title, JSON.stringify(at)).toBeGreaterThanOrEqual(at.tile - 16);
    }, 60_000);

    it("shows the grandchild on the board while the search finds it, saying the card it sits under, and none once the words go", async () => {
      await wd.setSize(1280, 900);
      await wd.until("the parent on the board", () =>
        wd.find(tileOf(ids.parent)),
      );
      if (!(await wd.find('[data-testid="kanban-search"]')))
        await wd.click(
          await wd.until("the search's magnifier", () =>
            wd.find('[data-testid="kanban-search-open"]'),
          ),
        );
      const box = await wd.until("the search box", () =>
        wd.find('[data-testid="kanban-search"]'),
      );
      await wd.type(box, `Nested grandchild ${stamp} `);
      const grand = `[data-column-strip] ${tileOf(ids.grandchild)}`;
      await wd.until("the grandchild as a result", () => wd.find(grand));
      // The grandchild's own title shows it at once, and the count says
      // "Searching more…" until the board search answers, a pause after the
      // last key; the count read is the settled one.
      await wd.until("the board search's answer in the count", async () => {
        const count = await wd.run<string | null>(
          "return document.querySelector('[data-testid=\"kanban-shown\"]')?.textContent ?? null",
        );
        return count !== null && !count.endsWith("Searching more…")
          ? count
          : null;
      });
      const seen = await wd.run<{
        within: string | null;
        label: string | null;
        column: string | null;
        child: boolean;
        count: string | null;
        tile: number;
        title: number;
      }>(
        `const tile = document.querySelector(arguments[0]);
         const open = tile.querySelector('[data-board-card-id]');
         return { within: tile.querySelector('[data-within]')?.textContent ?? null,
           label: open.getAttribute('aria-label'),
           column: tile.closest('[data-column]')?.getAttribute('data-column') ?? null,
           child: document.querySelector(arguments[1]) !== null,
           count: document.querySelector('[data-testid="kanban-shown"]')?.textContent ?? null,
           tile: tile.getBoundingClientRect().width,
           title: open.getBoundingClientRect().width };`,
        grand,
        `[data-column-strip] [data-board-card-id="${ids.child}"]`,
      );
      const said = JSON.stringify(seen);
      expect(seen.within, said).toBe(`in: Nested child ${stamp}`);
      expect(seen.label, said).toContain(`, in: Nested child ${stamp}`);
      expect(seen.column, said).toBe("blocked");
      expect(seen.child, said).toBe(false);
      expect(seen.count, said).toMatch(/^1 of \d+ cards$/);
      expect(seen.title, said).toBeGreaterThanOrEqual(seen.tile - 16);
      if (SHOTS) {
        mkdirSync(SHOTS, { recursive: true });
        writeFileSync(
          path.join(SHOTS, "nested-search-result.png"),
          await wd.screenshot(),
        );
      }
      await wd.clear(box);
      await wd.until("no sub-card once the words go", async () =>
        (await wd.find(grand)) === null ? true : null,
      );
      expect(await wd.find(tileOf(ids.parent))).not.toBeNull();
      expect(await wd.find("[data-column-strip] [data-within]")).toBeNull();
    }, 60_000);
  },
);
