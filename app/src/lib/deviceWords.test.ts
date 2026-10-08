// @vitest-environment node
import { readdirSync, readFileSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import { parseSync } from "vite";
import { describe, expect, it } from "vitest";

/**
 * An iPad pairs and connects as an iPhone does, so a sentence that says
 * "phone" is wrong on one of them. Words the person reads say "device", or
 * the device's own kind where the text is about this one.
 */
const SRC = resolve(__dirname, "..");
const PHONE = /\bphones?\b/i;

/**
 * Kept only while the desktop's own refusal names this place by these words
 * (`COMMANDS_PLACE` in `src-tauri/src/modules/remote/rpc.rs`): renaming one
 * side alone sends the reader to a heading that does not exist.
 */
const KEPT = new Set(["What the phone may start"]);

/** Attributes and calls whose strings are names, never prose. */
const NAME_ATTR = /^(data-|className$|key$|id$|htmlFor$|name$|type$|role$)/;
const NAME_CALL =
  /^(invoke|listen|emit|getByTestId|querySelector|querySelectorAll|getPropertyValue|setProperty|removeProperty)$/;

type Node = { type: string; start: number; [field: string]: unknown };

function isNode(v: unknown): v is Node {
  return (
    typeof v === "object" &&
    v !== null &&
    typeof (v as { type?: unknown }).type === "string"
  );
}

/** Every node under `node`, each with the node that holds it. */
function walk(
  node: unknown,
  parent: Node | null,
  visit: (n: Node, parent: Node | null) => void,
): void {
  if (Array.isArray(node)) {
    for (const child of node) walk(child, parent, visit);
    return;
  }
  if (!isNode(node)) return;
  visit(node, parent);
  for (const [field, value] of Object.entries(node)) {
    if (field !== "parent" && typeof value === "object" && value !== null) {
      walk(value, node, visit);
    }
  }
}

function sources(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const path = join(dir, e.name);
    if (e.isDirectory()) return sources(path);
    if (!/\.(ts|tsx)$/.test(e.name)) return [];
    if (/\.(test|spec)\.|test-support|\.d\.ts$/.test(e.name)) return [];
    return [path];
  });
}

/** The text a node carries, when it is a string a person could read. */
function textOf(n: Node): string | null {
  if (n.type === "Literal" && typeof n.value === "string") return n.value;
  if (n.type === "JSXText" && typeof n.value === "string") return n.value;
  if (n.type === "TemplateElement") {
    const v = n.value as { cooked?: string | null; raw: string };
    return v.cooked ?? v.raw;
  }
  return null;
}

/** Whether the string is a name the code uses, never prose. */
function isName(n: Node, up: Node | null): boolean {
  if (up === null) return false;
  if (
    up.type === "ImportDeclaration" ||
    up.type === "ExportNamedDeclaration" ||
    up.type === "ExportAllDeclaration" ||
    up.type === "TSLiteralType" ||
    up.type === "ImportExpression"
  )
    return true;
  if (up.type === "Property" && up.key === n) return true;
  if (up.type === "JSXAttribute") {
    const name = (up.name as { name?: unknown }).name;
    return typeof name === "string" && NAME_ATTR.test(name);
  }
  if (up.type === "CallExpression") {
    const c = up.callee as Node;
    const name =
      c.type === "Identifier"
        ? c.name
        : c.type === "MemberExpression"
          ? (c.property as { name?: unknown }).name
          : "";
    return typeof name === "string" && NAME_CALL.test(name);
  }
  return false;
}

/** Every string a person could read that says "phone", as `file:line: text`. */
function phoneProse(file: string, code = readFileSync(file, "utf8")): string[] {
  const parsed = parseSync(file, code, {
    lang: file.endsWith(".tsx") ? "tsx" : "ts",
  });
  if (parsed.errors.length > 0) {
    throw new Error(`could not parse ${file}: ${parsed.errors[0].message}`);
  }
  const found: string[] = [];
  walk(parsed.program, null, (n, up) => {
    const text = textOf(n);
    if (text === null || !PHONE.test(text) || KEPT.has(text.trim())) return;
    // One word with no space is a key, a token or a search keyword.
    if (!/\s/.test(text.trim())) return;
    if (isName(n, up)) return;
    const line = code.slice(0, n.start).split("\n").length;
    found.push(
      `${relative(SRC, file)}:${line}: ${text.trim().replace(/\s+/g, " ")}`,
    );
  });
  return found;
}

describe("words a person reads", () => {
  it("the scan sees prose that says phone, and skips names that do", () => {
    const probe = [
      'import { PhoneScope } from "./PhoneScope";',
      'type Only = "phone" | "desktop";',
      'const keys = { phone: "x", only: "phone", "a phone key": 1 };',
      'const tel = "--phone-tab-bar-height";',
      'invoke("remote phone list");',
      'toast.error("Your phone was not told.");',
      // A template literal in the probe's source, not one in this file.
      "const many = (n: number) => `$" + "{n} phones waiting`;",
      "const ui = (",
      '  <div data-testid="phone link" className="phone x">',
      "    Pair another phone",
      "    <span>Pair another iPhone</span>",
      "  </div>",
      ");",
    ].join("\n");
    const at = (s: string) => s.replace(/^[^:]+:\d+: /, "");
    expect(phoneProse(join(SRC, "probe.tsx"), probe).map(at)).toEqual([
      "Your phone was not told.",
      "phones waiting",
      "Pair another phone",
    ]);
  });

  it("say device, or this device's own kind, never phone", () => {
    expect(sources(SRC).flatMap((f) => phoneProse(f))).toEqual([]);
  });
});
