import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

/**
 * The page never focuses, floats or bounces its own window. Its only ways are
 * the backend commands `focus_this_window` and `call_attention_to_window`,
 * which bring a window forward only when the build may be seen: a test build
 * pulling itself forward would take the developer's focus. The backend checks
 * that the capabilities never grant the direct calls; this walk catches the
 * call itself in the change that adds it.
 */

/** Each direct call, in the plugin's API and in its raw IPC name. */
const DIRECT = [
  ".setFocus(",
  "plugin:window|set_focus",
  "requestUserAttention",
  "plugin:window|request_user_attention",
  "setAlwaysOnTop",
  "plugin:window|set_always_on_top",
] as const;

const ALLOWED_WAY =
  'invoke("focus_this_window") or invoke("call_attention_to_window")';

/** `text` without whitespace, so `w . setFocus (` is the same call. */
const compact = (text: string): string => text.replace(/\s+/g, "");

/** The lines of one file that hold a direct call, as `file:line: text`. */
function directCallsIn(file: string, text: string): string[] {
  const hits: string[] = [];
  text.split("\n").forEach((line, i) => {
    const c = compact(line);
    if (DIRECT.some((call) => c.includes(compact(call))))
      hits.push(`${file}:${i + 1}: ${line.trim()}`);
  });
  return hits;
}

const SRC = fileURLToPath(new URL("../", import.meta.url));
const SOURCE = /\.tsx?$/;
const TEST = /\.test\./;

/** Every direct call in `src/`, tests apart: they name the calls to fake them. */
function scan(): { files: number; hits: string[] } {
  let files = 0;
  const hits: string[] = [];
  const walk = (dir: string): void => {
    for (const e of readdirSync(dir, { withFileTypes: true })) {
      const at = `${dir}${e.name}`;
      if (e.isDirectory()) walk(`${at}/`);
      else if (SOURCE.test(e.name) && !TEST.test(e.name)) {
        files += 1;
        hits.push(
          ...directCallsIn(at.slice(SRC.length), readFileSync(at, "utf8")),
        );
      }
    }
  };
  walk(SRC);
  return { files, hits };
}

describe("the page never pulls a window forward directly", () => {
  it("no source file calls a direct window-forward API", () => {
    const { files, hits } = scan();
    expect(files, "no source read under src/").toBeGreaterThan(0);
    expect(
      hits,
      `the page can pull a window forward directly; use ${ALLOWED_WAY}:\n${hits.join("\n")}`,
    ).toEqual([]);
  });

  // The positive control: a scan that matched nothing it was handed would
  // pass any source. The match is plain text, so a comment or a string that
  // names a call counts too.
  it.each([
    "await getCurrentWindow().setFocus();",
    "win . setFocus ( )",
    'invoke("plugin:window|set_focus", { label })',
    "await w.requestUserAttention(UserAttentionType.Critical);",
    'invoke("plugin:window|request_user_attention", { value: 1 })',
    "await w.setAlwaysOnTop(true);",
    'invoke("plugin:window|set_always_on_top", { value: true })',
    "// then w.setFocus() raises it",
    'const name = "requestUserAttention";',
    "other.setFocus(x)",
  ])("sees %s", (line) => {
    expect(directCallsIn("a.ts", line)).toHaveLength(1);
  });

  it.each([
    "const [focus, setFocus] = useState(null);",
    "setFocus(id);",
    "setFocusQuestionId(null);",
    'invoke("focus_this_window")',
    'invoke("call_attention_to_window")',
    "w.onFocusChanged(({ payload }) => setFocused(payload))",
    "el.focus();",
  ])("passes %s", (line) => {
    expect(directCallsIn("a.ts", line)).toEqual([]);
  });

  it("names the file and the line", () => {
    expect(directCallsIn("x/a.tsx", "ok\n  w.setFocus();")).toEqual([
      "x/a.tsx:2: w.setFocus();",
    ]);
  });
});
