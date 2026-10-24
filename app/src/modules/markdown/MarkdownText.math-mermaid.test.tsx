// @vitest-environment jsdom

import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { MarkdownText } from "./MarkdownText";

afterEach(cleanup);

describe("MarkdownText math", () => {
  it.each([
    undefined,
    2,
  ] as const)("renders real KaTeX as MathML alone under heading %s", (headingUnder) => {
    const { container } = render(
      <MarkdownText
        headingUnder={headingUnder}
        text={"$$\n\\frac{a^2}{b} = \\sqrt{c}\n$$"}
      />,
    );
    expect(container.querySelectorAll(".katex")).toHaveLength(1);
    expect(container.querySelector("math")?.getAttribute("display")).toBe(
      "block",
    );
    expect(container.querySelector("mfrac")).not.toBeNull();
    expect(container.querySelector("msqrt")).not.toBeNull();
    expect(container.querySelector("annotation")?.textContent).toBe(
      "\\frac{a^2}{b} = \\sqrt{c}",
    );
    // The platform draws MathML with its own math font: KaTeX's HTML layout
    // needs KaTeX's font files, and Hylla ships no fonts (DL-729).
    expect(container.querySelector(".katex-html")).toBeNull();
  });

  it("leaves currency, single-dollar expressions, and pasted bare LaTeX unchanged", () => {
    const text = String.raw`Pay $5 or $10. Inline $a^2 + b^2 = c^2$. Bare \frac{a}{b}.`;
    const { container } = render(<MarkdownText text={text} />);
    expect(container.textContent).toBe(text);
    expect(container.querySelector(".katex, math")).toBeNull();
  });

  it("keeps inline and fenced math source as code and Mermaid as code", async () => {
    const { container } = render(
      <MarkdownText
        text={[
          "`$$x^2$$`",
          "```latex\n$$\nE = mc^2\n$$\n```",
          "```math\nx^2\n```",
          "```mermaid\ngraph TD\n  A[Start] --> B[End]\n```",
          "After.",
        ].join("\n\n")}
      />,
    );
    await screen.findByText("After.");
    await waitFor(() =>
      expect(container.textContent).toContain("A[Start] --> B[End]"),
    );
    expect(container.querySelectorAll("pre")).toHaveLength(3);
    // Only a `math` fence changes its name; every other fence keeps its own.
    expect(
      [...container.querySelectorAll(".not-prose span.uppercase")].map(
        (label) => label.textContent,
      ),
    ).toEqual(["latex", "latex", "mermaid"]);
    expect(container.querySelector("code")?.textContent).toBe("$$x^2$$");
    expect(container.textContent).toContain("E = mc^2");
    expect(
      container.querySelector('.katex, math, [data-streamdown="mermaid"]'),
    ).toBeNull();
  });

  it.each([
    String.raw`\href{https://evil.example}{open}`,
    String.raw`\includegraphics{https://evil.example/pixel.png}`,
    String.raw`\htmlStyle{background:url(https://evil.example/pixel.png)}{x}`,
  ])("refuses trusted commands in untrusted math: %s", (command) => {
    const { container } = render(
      <MarkdownText untrusted text={`$$\n${command}\n$$`} />,
    );
    expect(container.querySelector(".katex")).not.toBeNull();
    expect(container.querySelector("a, img")).toBeNull();
    const pointing = [...container.querySelectorAll("*")].flatMap((el) =>
      [...el.attributes]
        .filter((a) => a.value.includes("evil.example"))
        .map((a) => `${el.tagName} ${a.name}`),
    );
    expect(pointing).toEqual([]);
    expect(container.textContent).toContain(command.split("{")[0]);
  });

  it("shows invalid LaTeX as readable source instead of throwing", () => {
    const { container } = render(<MarkdownText text={"$$\n\\frac{\n$$"} />);
    expect(container.querySelector(".katex-error")).not.toBeNull();
    expect(container.textContent).toContain("\\frac{");
  });

  it("lets the keyboard reach a formula, so a wide one scrolls without a mouse", () => {
    const { container } = render(
      <MarkdownText untrusted text={"Text.\n\n$$\nx^2\n$$"} />,
    );
    const display = container.querySelector<HTMLElement>("[data-math-block]");
    expect(display?.querySelector("math")?.getAttribute("display")).toBe(
      "block",
    );
    expect(display?.tabIndex).toBe(0);
    expect(display?.getAttribute("role")).toBe("group");
    expect(display?.getAttribute("aria-label")).toBe("Formula");
    expect(container.querySelectorAll("[tabindex]")).toHaveLength(1);
  });

  it("scrolls a wide formula by arrows, Home and End, and leaves a narrow one's keys alone", () => {
    const { container } = render(
      <MarkdownText untrusted text={"$$\nx^2\n$$"} />,
    );
    const display = container.querySelector<HTMLElement>("[data-math-block]");
    if (display === null) throw new Error("no formula block");
    // jsdom lays nothing out: give the block a scroll position it keeps.
    let at = 0;
    Object.defineProperty(display, "scrollLeft", {
      configurable: true,
      get: () => at,
      set: (v: number) => {
        at = Math.max(
          0,
          Math.min(v, display.scrollWidth - display.clientWidth),
        );
      },
    });
    const size = (scroll: number, client: number) => {
      Object.defineProperty(display, "scrollWidth", {
        configurable: true,
        value: scroll,
      });
      Object.defineProperty(display, "clientWidth", {
        configurable: true,
        value: client,
      });
    };
    size(100, 100);
    expect(fireEvent.keyDown(display, { key: "ArrowRight" })).toBe(true);
    expect(display.scrollLeft).toBe(0);
    size(1000, 100);
    expect(fireEvent.keyDown(display, { key: "ArrowRight" })).toBe(false);
    expect(display.scrollLeft).toBe(40);
    fireEvent.keyDown(display, { key: "ArrowLeft" });
    expect(display.scrollLeft).toBe(0);
    fireEvent.keyDown(display, { key: "End" });
    expect(display.scrollLeft).toBeGreaterThan(0);
    fireEvent.keyDown(display, { key: "Home" });
    expect(display.scrollLeft).toBe(0);
    expect(
      fireEvent.keyDown(display, { key: "ArrowRight", metaKey: true }),
    ).toBe(true);
    expect(fireEvent.keyDown(display, { key: "Tab" })).toBe(true);
    // A modifier belongs to the app or the system, never to the formula.
    for (const mod of ["altKey", "ctrlKey", "shiftKey"] as const) {
      expect(
        fireEvent.keyDown(display, { key: "ArrowRight", [mod]: true }),
      ).toBe(true);
      expect(display.scrollLeft).toBe(0);
    }
  });

  it("makes only a display formula a focus stop, never inline code or a plain span", () => {
    const { container } = render(
      <MarkdownText
        untrusted
        text={
          'a <code class="language-math">x^2</code> b <span>plain</span> <span class="katex">k</span>'
        }
      />,
    );
    expect(container.querySelector("code")?.textContent).toBe("x^2");
    expect(
      container.querySelector("[data-math-block], [tabindex], [role='group']"),
    ).toBeNull();
  });

  it.each([
    String.raw`a <code class="language-math">\raisebox{-30em}{SPOOFA}</code> b`,
    String.raw`a <code class="language-math math-inline">\rule[-50em]{1em}{1em}</code> b`,
    String.raw`a <code class="language-math language-ts">\raisebox{-30em}{Z}</code> b`,
    'a <code class="math-inline">x^2</code> b',
    'a <code class="math-display">x^2</code> b',
    'a <span class="math-inline">x^2</span> b',
    '<div class="math-display">x^2</div>',
    '<p class="language-math">x^2</p>',
  ])("never draws math from raw HTML outside a Markdown block: %s", (text) => {
    // Markdown makes math only as `pre > code.language-math`; anything else
    // would draw inline, outside the clipped formula block.
    const { container } = render(<MarkdownText untrusted text={text} />);
    expect(container.querySelector(".katex, math")).toBeNull();
    const source = /<[^>]+>([^<]*)</.exec(text)?.[1] ?? "";
    expect(container.textContent).toContain(source);
  });

  it("draws raw HTML in the Markdown block shape as a clipped formula block", () => {
    const { container } = render(
      <MarkdownText
        untrusted
        text={'<pre><code class="language-math">x^2</code></pre>'}
      />,
    );
    const block = container.querySelector("[data-math-block]");
    expect(block?.querySelector("math")?.getAttribute("display")).toBe("block");
  });

  it("scrolls a tall formula by the up and down arrows, and leaves a short one's keys alone", () => {
    const { container } = render(
      <MarkdownText untrusted text={"$$\nx^2\n$$"} />,
    );
    const display = container.querySelector<HTMLElement>("[data-math-block]");
    if (display === null) throw new Error("no formula block");
    let at = 0;
    Object.defineProperty(display, "scrollTop", {
      configurable: true,
      get: () => at,
      set: (v: number) => {
        at = Math.max(
          0,
          Math.min(v, display.scrollHeight - display.clientHeight),
        );
      },
    });
    const size = (scroll: number, client: number) => {
      Object.defineProperty(display, "scrollHeight", {
        configurable: true,
        value: scroll,
      });
      Object.defineProperty(display, "clientHeight", {
        configurable: true,
        value: client,
      });
    };
    size(100, 100);
    expect(fireEvent.keyDown(display, { key: "ArrowDown" })).toBe(true);
    expect(display.scrollTop).toBe(0);
    size(1000, 100);
    expect(fireEvent.keyDown(display, { key: "ArrowDown" })).toBe(false);
    expect(display.scrollTop).toBe(40);
    expect(fireEvent.keyDown(display, { key: "ArrowUp" })).toBe(false);
    expect(display.scrollTop).toBe(0);
    expect(
      fireEvent.keyDown(display, { key: "ArrowDown", shiftKey: true }),
    ).toBe(true);
    expect(display.scrollTop).toBe(0);
  });

  it("marks which way a formula overflows and which way there is more to see", () => {
    const { container } = render(
      <MarkdownText untrusted text={"$$\nx^2\n$$"} />,
    );
    const display = container.querySelector<HTMLElement>("[data-math-block]");
    if (display === null) throw new Error("no formula block");
    // jsdom lays nothing out: fits until sizes are given.
    expect(display.dataset.overflow).toBe("");
    expect(display.dataset.more).toBe("");
    const set = (sizes: Record<string, number>) => {
      for (const [key, value] of Object.entries(sizes))
        Object.defineProperty(display, key, { configurable: true, value });
      fireEvent.scroll(display);
    };
    set({
      scrollWidth: 1000,
      clientWidth: 100,
      scrollLeft: 0,
      scrollHeight: 50,
      clientHeight: 50,
      scrollTop: 0,
    });
    expect(display.dataset.overflow).toBe("x");
    expect(display.dataset.more).toBe("x");
    set({ scrollLeft: 900 });
    expect(display.dataset.overflow).toBe("x");
    expect(display.dataset.more).toBe("");
    set({ scrollLeft: 899.5 });
    expect(display.dataset.more).toBe("");
    set({ scrollLeft: 899 });
    expect(display.dataset.more).toBe("");
    set({ scrollLeft: 898.5 });
    expect(display.dataset.more).toBe("x");
    set({ scrollLeft: 898, scrollHeight: 500, clientHeight: 300 });
    expect(display.dataset.overflow).toBe("x y");
    expect(display.dataset.more).toBe("x y");
    set({ scrollTop: 200 });
    expect(display.dataset.more).toBe("x");
  });

  it("keeps a multi-line $$ block as written inside a one-line heading or label", () => {
    const text = "$$\n\\rule[-50em]{1em}{1em}\n$$";
    const { container } = render(<MarkdownText untrusted inline text={text} />);
    expect(container.querySelector(".katex, math")).toBeNull();
    expect(container.textContent).toContain(String.raw`\rule[-50em]{1em}{1em}`);
  });

  it.each([
    "$$x^2$$",
    "  $$x^2$$  ",
  ])("draws a line holding only %j as a block", (text) => {
    const { container } = render(<MarkdownText untrusted text={text} />);
    expect(container.querySelectorAll("[data-math-block]")).toHaveLength(1);
    expect(container.querySelector("math")?.getAttribute("display")).toBe(
      "block",
    );
    expect(container.querySelector("annotation")?.textContent).toBe("x^2");
  });

  it.each([
    "$x^2$",
    "$$x^2$$ after.",
    "Before $$ x $$ after.",
    "Before $$x^2$$ after.",
  ])("keeps %j exactly as written", (text) => {
    const { container } = render(<MarkdownText untrusted text={text} />);
    expect(container.querySelector(".katex, math")).toBeNull();
    expect(container.textContent).toBe(text);
  });

  it.each([
    "$$",
    "$$$$",
    "$$ $$",
    "$$\n\n$$",
  ])("shows blank math %j as written, never an empty formula", (text) => {
    const { container } = render(<MarkdownText untrusted text={text} />);
    expect(
      container.querySelector(".katex, math, [data-math-block]"),
    ).toBeNull();
    expect(container.textContent).toBe(text);
  });

  it.each([
    "Before $$x^2$$ after.",
    "Pay $$5 and $$10 later.",
    "# Title $$x^2$$",
    "- item $$x^2$$",
    "**$$x^2$$**",
  ])("keeps $$…$$ inside a line as written: %j", (text) => {
    const { container } = render(<MarkdownText untrusted text={text} />);
    expect(container.querySelector(".katex, math")).toBeNull();
    expect(container.textContent).toContain(text.replace(/^[-#] |\*\*/g, ""));
  });

  it("keeps a lone $$…$$ as written inside a one-line heading or label", () => {
    const { container } = render(
      <MarkdownText untrusted inline text="$$x^2$$" />,
    );
    expect(container.querySelector(".katex, math")).toBeNull();
    expect(container.textContent).toBe("$$x^2$$");
  });

  it.each([
    String.raw`Pick <pre><code class="language-math">\rule[-50em]{1em}{1em}</code></pre> now`,
    '<pre><code class="language-math math-inline">x^2</code></pre>',
    '<table><tr><td><pre><code class="language-math">x^2</code></pre></td></tr></table>',
  ])("draws no formula from raw HTML inside a one-line heading or label: %s", (text) => {
    // A question's headline is an `h3`: a formula block there is a focus
    // stop inside a heading, and in an inline run its height cap is lost.
    const { container } = render(<MarkdownText untrusted inline text={text} />);
    expect(
      container.querySelector(".katex, math, [data-math-block]"),
    ).toBeNull();
    expect(container.textContent).toContain(
      /<code[^>]*>([^<]*)</.exec(text)?.[1] ?? "",
    );
  });

  it.each([
    String.raw`\rule{500em}{1em}`,
    String.raw`\rule{1em}{500em}`,
    String.raw`x\hspace{500em}y`,
  ])("caps every size untrusted math sets: %s", (command) => {
    const { container } = render(
      <MarkdownText untrusted text={`$$\n${command}\n$$`} />,
    );
    expect(container.querySelector(".katex")).not.toBeNull();
    const sizes = [...container.querySelectorAll("*")]
      .flatMap((el) => [...el.attributes])
      .flatMap((a) => [...a.value.matchAll(/(-?[\d.]+)em/g)])
      .map((m) => Number(m[1]));
    expect(sizes.length).toBeGreaterThan(0);
    expect(Math.max(...sizes)).toBeLessThanOrEqual(10);
  });

  it("does not auto-close inline malformed delimiters", () => {
    const { container } = render(<MarkdownText text="Before $$x + 1 after." />);
    expect(container.querySelector(".katex, math")).toBeNull();
    expect(container.textContent).toBe("Before $$x + 1 after.");
  });
});
