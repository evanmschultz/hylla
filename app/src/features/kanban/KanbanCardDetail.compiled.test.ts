// @vitest-environment node
/**
 * The React Compiler takes the components and hooks of the card detail: one
 * it skips draws all it holds on each draw of the card, and a keystroke in
 * the reply box draws the whole card. The compiler skips a function quietly,
 * so this test asks it which ones it took.
 */

import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import reactCompiler, { type LoggerEvent } from "babel-plugin-react-compiler";
import { expect, it } from "vitest";

const path = new URL("./KanbanCardDetail.tsx", import.meta.url).pathname;
const source = readFileSync(path, "utf8");
// Babel as Vite runs it; it ships no types of its own.
const babel = createRequire(import.meta.url)("@babel/core") as {
  transformSync(code: string, options: object): unknown;
};

/** The names of the functions the compiler took, and why it skipped others. */
function compiled(): { took: string[]; skipped: string[] } {
  const took: string[] = [];
  const skipped: string[] = [];
  babel.transformSync(source, {
    filename: path,
    babelrc: false,
    configFile: false,
    parserOpts: { plugins: ["typescript", "jsx"] },
    plugins: [
      // Mirrors reactCompilerPreset({ target: "19" }) in app/vite.config.ts; change both together.
      [
        reactCompiler,
        {
          target: "19",
          panicThreshold: "none",
          logger: {
            logEvent(_file: string | null, event: LoggerEvent) {
              if (event.kind === "CompileSuccess" && event.fnName !== null)
                took.push(event.fnName);
              if (event.kind === "CompileError")
                skipped.push(JSON.stringify(event));
            },
          },
        },
      ],
    ],
  });
  return { took, skipped };
}

// Every component and hook the file declares at its top level.
const declared = [
  ...source.matchAll(/^(?:export )?function ((?:[A-Z]|use[A-Z])\w*)/gm),
].map((m) => m[1]);

it("the React Compiler takes every component and hook of the card detail but the card itself", () => {
  const { took, skipped } = compiled();
  const missing = declared.filter(
    (name) => name !== "KanbanCardDetail" && !took.includes(name),
  );
  expect(missing, skipped.join("\n")).toEqual([]);
  expect(declared).toContain("CommentForm");
}, 30_000);

it("the React Compiler takes the card itself", () => {
  const { took, skipped } = compiled();
  expect(took, skipped.join("\n")).toContain("KanbanCardDetail");
}, 30_000);
