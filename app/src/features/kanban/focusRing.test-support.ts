import { loadAppDesign } from "@/styles/tailwindDesign";

let design: ReturnType<typeof loadAppDesign> | null = null;

/** Each of an element's classes and what it draws, as the app's Tailwind compiles it. */
export async function drawnBy(
  el: HTMLElement,
): Promise<{ token: string; css: string }[]> {
  design ??= loadAppDesign();
  const d = await design;
  return el.className
    .split(/\s+/)
    .filter((t) => t !== "")
    .map((token) => ({ token, css: d.candidatesToCss([token])[0] ?? "" }));
}

/**
 * The element's focus ring as drawn: whether there is one, whether it sits
 * outside the box or inside it, and whether the box keeps room at its sides
 * at every width.
 */
export async function ringOf(el: HTMLElement) {
  const drawn = await drawnBy(el);
  const onFocus = drawn.filter((d) => d.css.includes("&:focus-visible"));
  const offsets = onFocus.flatMap(
    (d) => d.css.match(/outline-offset:\s*([^;]+);/)?.slice(1) ?? [],
  );
  const offset =
    offsets.length !== 1
      ? `${offsets.length} offsets`
      : /^-|\*\s*-1\)$/.test(offsets[0])
        ? "inside"
        : /^[1-9]/.test(offsets[0])
          ? "outside"
          : offsets[0];
  return {
    ring: onFocus.some((d) => /outline-width:\s*[1-9]/.test(d.css)),
    offset,
    // A class with no variant pads at every width, not only past a breakpoint.
    sideRoom: drawn.some(
      (d) =>
        !d.token.includes(":") &&
        /padding-inline:\s*calc\(var\(--spacing\) \* [1-9]/.test(d.css),
    ),
  };
}

/** Whether the box keeps room above and below its words, at every width. */
export async function hasBlockRoom(el: HTMLElement): Promise<boolean> {
  const drawn = await drawnBy(el);
  return drawn.some(
    (d) =>
      !d.token.includes(":") &&
      /padding-block:\s*calc\(var\(--spacing\) \* [0-9.]*[1-9]/.test(d.css),
  );
}
