import { AxeBuilder, assertClean, WCAG_TAGS } from "./a11y-scan";
import type { Page } from "@playwright/test";

const DIALOG = '[data-testid="kanban-options-dialog"]';

/** Only an opaque options sheet can make a difference behind it irrelevant. */
export async function assertOptionsDialogContrast(page: Page): Promise<void> {
  const results = await new AxeBuilder({ page })
    .withTags([...WCAG_TAGS, "wcag22aa"])
    .include(DIALOG)
    .analyze();
  assertClean(results.violations, "options dialog");
  await page.evaluate(
    ({ incomplete, selector }) => {
      const refuse = (reason: string): never => {
        throw new Error(`options contrast: ${reason}`);
      };
      const dialog = document.querySelector(selector);
      const descriptions = dialog?.querySelectorAll(
        '[data-slot="dialog-description"]',
      );
      if (!dialog || descriptions?.length !== 1)
        refuse("exact description missing");
      const description = descriptions![0];
      if (
        incomplete.length > 0 &&
        (incomplete.length !== 1 || incomplete[0].nodes.length !== 1)
      )
        refuse("more than the sole description incomplete");
      // Resolve axe's complete selector, not a generated-id pattern or message text.
      for (const result of incomplete) {
        for (const node of result.nodes) {
          const checks = [...node.any, ...node.all, ...node.none];
          if (
            result.id !== "color-contrast" ||
            node.target.length !== 1 ||
            typeof node.target[0] !== "string" ||
            document.querySelector(node.target[0]) !== description ||
            checks.length !== 1 ||
            checks[0].id !== "color-contrast" ||
            checks[0].data?.messageKey !== "elmPartiallyObscuring"
          ) {
            refuse(
              `unaccepted incomplete ${JSON.stringify({ rule: result.id, node })}`,
            );
          }
        }
      }
      interface Color {
        red: number;
        green: number;
        blue: number;
        alpha: number;
        parseString(value: string): Color;
      }
      interface Axe {
        version: string;
        setup(root: Document): void;
        teardown(): void;
        commons: {
          dom: {
            getVisibleChildTextRects(node: Element): DOMRectReadOnly[];
            getTextElementStack(node: Element): Element[][];
            reduceToElementsBelowFloating(
              stack: Element[],
              node: Element,
            ): Element[];
          };
          color: {
            Color: new () => Color;
            getBackgroundStack(node: Element): Element[] | null;
            incompleteData: { clear(): void; get(key: string): unknown };
          };
        };
      }
      const axe = (window as unknown as { axe: Axe }).axe;
      if (axe.version !== "4.13.0") refuse(`unreviewed axe ${axe.version}`);
      const parse = (value: string): Color => {
        // Validate the gamut before using axe's parser: its conversion clips.
        const perceptual =
          /^ok(lab|lch)\(([\d.e+-]+)(%?)\s+([\d.e+-]+)\s+([\d.e+-]+)(?:\s*\/\s*([\d.]+)(%?))?\)$/.exec(
            value,
          );
        if (perceptual) {
          const l = Number(perceptual[2]) / (perceptual[3] ? 100 : 1);
          const c = Number(perceptual[4]),
            h = (Number(perceptual[5]) * Math.PI) / 180;
          const a = perceptual[1] === "lch" ? c * Math.cos(h) : c;
          const b =
            perceptual[1] === "lch" ? c * Math.sin(h) : Number(perceptual[5]);
          const ll = (l + 0.3963377774 * a + 0.2158037573 * b) ** 3;
          const mm = (l - 0.1055613458 * a - 0.0638541728 * b) ** 3;
          const ss = (l - 0.0894841775 * a - 1.291485548 * b) ** 3;
          const channels = [
            4.0767416621 * ll - 3.3077115913 * mm + 0.2309699292 * ss,
            -1.2684380046 * ll + 2.6097574011 * mm - 0.3413193965 * ss,
            -0.0041960863 * ll - 0.7034186147 * mm + 1.707614701 * ss,
          ];
          if (!channels.every((v) => Number.isFinite(v) && v >= 0 && v <= 1))
            refuse(`unsupported out-of-sRGB colour ${value}`);
        } else if (
          !/^rgba?\([\d.,%\s/]+\)$/.test(value) &&
          value !== "transparent"
        ) {
          refuse(`unsupported colour ${value}`);
        }
        const color = new axe.commons.color.Color().parseString(value);
        if (
          ![color.red, color.green, color.blue, color.alpha].every(
            Number.isFinite,
          ) ||
          color.alpha < 0 ||
          color.alpha > 1
        )
          refuse(`unparseable colour ${value}`);
        return color;
      };
      const plain = (node: Element): CSSStyleDeclaration => {
        const css = getComputedStyle(node);
        if (
          css.opacity !== "1" ||
          css.filter !== "none" ||
          css.getPropertyValue("backdrop-filter") !== "none" ||
          css.mixBlendMode !== "normal" ||
          css.backgroundBlendMode !== "normal" ||
          css.backgroundImage !== "none" ||
          css.maskImage !== "none"
        )
          refuse(`uncertain paint on ${node.tagName}`);
        for (const pseudo of ["::before", "::after"]) {
          const content = getComputedStyle(node, pseudo).content;
          if (content !== "none" && content !== "normal" && content !== '""')
            refuse(`pseudo paint on ${node.tagName}`);
        }
        return css;
      };
      axe.setup(document);
      try {
        const { dom, color } = axe.commons;
        const backing = parse(plain(dialog!).backgroundColor);
        if (backing.alpha !== 1) refuse("nonopaque dialog backing");
        for (
          let node: Element | null = description;
          node;
          node = node.parentElement
        )
          plain(node);
        if (description.children.length !== 0)
          refuse("description has descendants");
        const css = plain(description);
        if (
          css.textShadow !== "none" ||
          Number.parseFloat(css.getPropertyValue("-webkit-text-stroke-width")) >
            0
        )
          refuse("uncertain text paint");
        const fill = css.getPropertyValue("-webkit-text-fill-color");
        const foreground = parse(fill || css.color);
        if (foreground.alpha !== 1) refuse("nonopaque text");
        const prefix = (stack: Element[], label: string): Element[] => {
          const end = stack.indexOf(dialog!);
          if (stack[0] !== description || end < 1)
            refuse(`${label}: cover or backing missing`);
          const visible = stack.slice(0, end + 1);
          for (const node of visible) {
            if (!node.contains(description))
              refuse(`${label}: overlapping descendant or cover`);
            const bg = parse(plain(node).backgroundColor);
            if (node !== dialog && bg.alpha !== 0)
              refuse(`${label}: intermediate paint`);
          }
          return visible;
        };
        const same = (a: Element[], b: Element[]) =>
          a.length === b.length && a.every((node, i) => node === b[i]);
        const rects = dom.getVisibleChildTextRects(description);
        const stacks = dom.getTextElementStack(description);
        if (rects.length === 0 || rects.length !== stacks.length)
          refuse("missing line stacks");
        const first = prefix(stacks[0], "raw line 0");
        stacks.forEach((stack, index) => {
          const reduced = dom.reduceToElementsBelowFloating(
            [...stack],
            description,
          );
          if (
            !same(first, prefix(stack, `raw line ${index}`)) ||
            !same(first, prefix(reduced, `reduced line ${index}`))
          )
            refuse(`line ${index}: identity differs before opaque backing`);
          const r = rects[index];
          if (r.width <= 0 || r.height <= 0)
            refuse(`line ${index}: empty rect`);
          for (const [x, y] of [
            [r.left + r.width / 2, r.top + r.height / 2],
            [
              r.left + Math.min(0.5, r.width / 2),
              r.top + Math.min(0.5, r.height / 2),
            ],
            [
              r.right - Math.min(0.5, r.width / 2),
              r.bottom - Math.min(0.5, r.height / 2),
            ],
            [
              r.left + Math.min(0.5, r.width / 2),
              r.bottom - Math.min(0.5, r.height / 2),
            ],
            [
              r.right - Math.min(0.5, r.width / 2),
              r.top + Math.min(0.5, r.height / 2),
            ],
          ]) {
            if (
              !same(
                first,
                prefix(
                  document.elementsFromPoint(x, y),
                  `native line ${index}`,
                ),
              )
            )
              refuse(
                `line ${index}: native identity differs before opaque backing`,
              );
          }
        });
        color.incompleteData.clear();
        const reconstructed = color.getBackgroundStack(description);
        if (
          incomplete.length > 0 &&
          (reconstructed !== null ||
            color.incompleteData.get("bgColor") !== "elmPartiallyObscuring")
        )
          refuse("original incomplete not reproduced");
        const luminance = (c: Color): number => {
          const linear = (v: number) => {
            const s = v / 255;
            return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
          };
          return (
            0.2126 * linear(c.red) +
            0.7152 * linear(c.green) +
            0.0722 * linear(c.blue)
          );
        };
        const fg = luminance(foreground),
          bg = luminance(backing);
        const ratio = (Math.max(fg, bg) + 0.05) / (Math.min(fg, bg) + 0.05);
        if (
          !/^\d+(?:\.\d+)?px$/.test(css.fontSize) ||
          !/^\d+$/.test(css.fontWeight)
        )
          refuse("unsupported font metrics");
        const points = (Number.parseFloat(css.fontSize) * 72) / 96;
        const required =
          points >= 18 || (points >= 14 && Number(css.fontWeight) >= 700)
            ? 3
            : 4.5;
        if (ratio < required)
          refuse(
            `WCAG AA contrast ${ratio} < ${required}; ${fill || css.color} on ${getComputedStyle(dialog!).backgroundColor}`,
          );
      } finally {
        axe.teardown();
      }
    },
    { incomplete: results.incomplete, selector: DIALOG },
  );
}
