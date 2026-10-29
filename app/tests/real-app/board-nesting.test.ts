import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { workResults, workWrite } from "../e2e/work-writes";
import { WebDriver } from "./webdriver";
import { compactLayout, type Rect } from "./compact-layout";

const DRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const DATA = process.env.HYLLA_REALAPP_DATA_DIR;
const CLI = process.env.HYLLA_REALAPP_CLI;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;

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
        expect(made, JSON.stringify(result)).toBeDefined();
        ids[key] = made!.node_id;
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
      expect(child).toBeDefined();
      const styled = await wd.invoke("hylla_card_style", {
        request: {
          card_id: ids.child,
          card_version: child!.version,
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
      const narrow = await wd.run<{ title: number; state: number }>(
        `const row = document.querySelector(arguments[0]); return {
        title: row.querySelector('[data-sub-card-id]').getBoundingClientRect().width,
        state: row.querySelector('select').getBoundingClientRect().width };`,
        `[data-sub-card-row="${ids.child}"]`,
      );
      expect(narrow.title, JSON.stringify(narrow)).toBeGreaterThanOrEqual(128);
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
        }>(
          `const row = document.querySelector(arguments[0]);
         return { title: row.querySelector('[data-sub-card-id]').getBoundingClientRect().width,
           state: row.querySelector('select').getBoundingClientRect().width,
           height: row.getBoundingClientRect().height };`,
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
          128,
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
        const compact = compactLayout(
          geometry.bounds,
          geometry.controls,
          geometry.rowHeight,
          geometry.gap,
          geometry.padding,
        );
        console.info(
          `Compact nested row (${mode}): ${JSON.stringify({ geometry, compact })}`,
        );
        expect(geometry.controls.length).toBeGreaterThanOrEqual(5);
        expect(compact.rows, JSON.stringify(geometry)).toBeLessThanOrEqual(2);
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
      expect(
        await wd.run<string>(
          "return document.querySelector(arguments[0]).getAttribute('aria-label')",
          `${row} [data-sub-card-attention]`,
        ),
      ).toContain("1 open question");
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
      await wd.press(" ");
      await wd.until("the additive child tile", () =>
        wd.find(`[data-board-card-id="${ids.child}"]`),
      );
      expect(await wd.find(`${tile} ${row}`)).not.toBeNull();
      expect(
        await wd.run<boolean>(
          "return document.activeElement === document.querySelector(arguments[0])",
          '[data-testid="kanban-sub-cards-separate"]',
        ),
      ).toBe(true);
      await wd.press(" ");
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
    });

    it("bounds compact headers across representative row widths", async () => {
      await wd.setSize(1280, 900);
      const back = await wd.find('[data-testid="kanban-card-back"]');
      if (back) await wd.click(back);
      await wd.until("the compact child for the width probe", () =>
        wd.find(`[data-sub-card-row="${ids.child}"]`),
      );
      const row = `[data-sub-card-row="${ids.child}"]`;
      for (const width of [290, 336, 480]) {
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
            const layout = compactLayout(
              geometry.bounds,
              geometry.controls,
              geometry.rowHeight,
              geometry.gap,
              geometry.padding,
            );
            const detail = JSON.stringify({
              width,
              title,
              kind,
              geometry,
              layout,
            });
            expect(geometry.controls.length, detail).toBeGreaterThanOrEqual(5);
            expect(layout.rows, detail).toBeLessThanOrEqual(2);
            expect(layout.contained, detail).toBe(true);
            expect(layout.overlap, detail).toBe(false);
            expect(layout.bounded, detail).toBe(true);
            expect(geometry.attentionFits, detail).toBe(true);
            expect(geometry.kindFits, detail).toBe(true);
          }
        }
      }
    });

    it("shows the full selected state in the opened narrow header", async () => {
      await wd.setSize(1280, 900);
      if (!(await wd.find('nav[aria-label="Card breadcrumb"]'))) {
        const child = await wd.find(`[data-sub-card-id="${ids.child}"]`);
        expect(child).not.toBeNull();
        await wd.click(child as string);
        await wd.until("the opened child breadcrumb", () =>
          wd.find('nav[aria-label="Card breadcrumb"]'),
        );
      }
      await wd.run(`const breadcrumb = document.querySelector('nav[aria-label="Card breadcrumb"]');
      const header = breadcrumb.parentElement.querySelector('[data-card-header]');
      if (!header) throw new Error('Opened card header is missing');
      header.style.width = '360px';
      header.style.maxWidth = '100%';
      header.setAttribute('data-narrow-header-probe', '');`);
      const picker = `[data-narrow-header-probe] [aria-label="State of Nested child ${stamp}"]`;
      await wd.until("the opened narrow header is visible", async () =>
        (await wd.run<boolean>(
          "return Array.from(document.querySelectorAll(arguments[0])).some(select => select.getBoundingClientRect().width > 0)",
          picker,
        ))
          ? true
          : null,
      );
      await wd.run(
        `const select = Array.from(document.querySelectorAll(arguments[0])).find(select => select.getBoundingClientRect().width > 0);
      const option = Array.from(select.options).find(option => option.textContent === 'Waiting on you');
      if (!option) throw new Error('Waiting on you is not declared');
      select.value = option.value;
      select.dispatchEvent(new Event('change', { bubbles: true }));`,
        picker,
      );
      await wd.until("the actual long state is saved", async () =>
        (await wd.run<string>(
          "return Array.from(document.querySelectorAll(arguments[0])).find(select => select.getBoundingClientRect().width > 0)?.selectedOptions[0].textContent",
          picker,
        )) === "Waiting on you"
          ? true
          : null,
      );
      const width = await wd.run<{ available: number; required: number }>(
        `const select = Array.from(document.querySelectorAll(arguments[0])).find(select => select.getBoundingClientRect().width > 0);
       const styles = getComputedStyle(select);
       const text = document.createElement('span');
       text.style.font = styles.font;
       text.style.whiteSpace = 'pre';
       text.textContent = select.selectedOptions[0].textContent;
       document.body.append(text);
       const required = text.getBoundingClientRect().width + 32;
       text.remove();
       return { available: select.getBoundingClientRect().width, required };`,
        picker,
      );
      expect(width.available, JSON.stringify(width)).toBeGreaterThanOrEqual(
        width.required,
      );
      if (SHOTS)
        writeFileSync(
          path.join(SHOTS, "nested-long-state.png"),
          await wd.screenshot(),
        );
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
      }>(
        `const row = document.querySelector(arguments[0]);
       const select = row.querySelector('select');
       const text = document.createElement('span');
       text.style.font = getComputedStyle(select).font;
       text.style.whiteSpace = 'pre';
       text.textContent = select.selectedOptions[0].textContent;
       document.body.append(text);
       const required = text.getBoundingClientRect().width + 32;
       text.remove();
       return { available: select.getBoundingClientRect().width, required,
         title: row.querySelector('[data-sub-card-id]').getBoundingClientRect().width };`,
        row,
      );
      expect(compact.available, JSON.stringify(compact)).toBeGreaterThanOrEqual(
        compact.required,
      );
      expect(compact.title, JSON.stringify(compact)).toBeGreaterThanOrEqual(
        128,
      );
    });
  },
);
