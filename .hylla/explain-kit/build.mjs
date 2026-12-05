#!/usr/bin/env node
// Builds one explainer page: node .hylla/explain-kit/build.mjs <page folder>
//
// It reads <page folder>/page.json (and meta.json when there is one), bundles the shared engine
// with the bundler the app already has (vite's rolldown, resolved from app/node_modules), and
// writes one self-contained <page folder>/index.html: the engine's script and styles and the page
// data inlined. It installs nothing and writes no other file.

import { readFile, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const kit = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(kit, "..", "..");

function fail(message) {
  console.error("build.mjs: " + message);
  process.exit(1);
}

if (process.argv.length !== 3) fail("usage: node .hylla/explain-kit/build.mjs <page folder>");
const pageDir = path.resolve(process.argv[2]);

async function readJson(file, required) {
  let text;
  try {
    text = await readFile(file, "utf8");
  } catch (e) {
    if (!required && e.code === "ENOENT") return null;
    fail("cannot read " + file + ": " + e.message);
  }
  try {
    return JSON.parse(text);
  } catch (e) {
    fail(file + " is not JSON: " + e.message);
  }
}

const KINDS = new Set(["step", "decision", "diff", "end", "note"]);
const BLOCKS = new Set(["p", "code", "quote", "table", "list"]);

/** The page's shape, checked so a slip fails here with its place named, not as a blank page. */
function check(page) {
  const errors = [];
  const str = (v) => typeof v === "string" && v.length > 0;
  const text = (v) => typeof v === "string";
  const optional = (v, at) => {
    if (v !== undefined && !str(v)) errors.push(at + ": when given, a non-empty string");
  };
  const obj = (v) => v !== null && typeof v === "object" && !Array.isArray(v);
  const blocks = (list, where) => {
    if (!Array.isArray(list)) return errors.push(where + ": must be a list of blocks");
    list.forEach((b, i) => {
      const at = where + "[" + i + "]";
      if (!obj(b) || !BLOCKS.has(b.type)) return errors.push(at + ": type must be one of " + [...BLOCKS].join(", "));
      if (b.type === "p" && !str(b.text)) errors.push(at + ": a p needs text");
      if (b.type === "quote" && !str(b.text)) errors.push(at + ": a quote needs text");
      if (b.type === "quote") optional(b.by, at + ".by");
      if (b.type === "quote" && b.card !== undefined && !(obj(b.card) && str(b.card.key) && str(b.card.title)))
        errors.push(at + ": a quote's card needs key and title");
      if (b.type === "code" && !(Array.isArray(b.paths) && b.paths.every(str))) errors.push(at + ": code needs paths");
      if (b.type === "list" && !(Array.isArray(b.items) && b.items.every(str))) errors.push(at + ": list needs items");
      if (
        b.type === "table" &&
        !(
          Array.isArray(b.head) &&
          b.head.every(text) &&
          Array.isArray(b.rows) &&
          b.rows.every((r) => Array.isArray(r) && r.every(text))
        )
      )
        errors.push(at + ": table needs head and rows, every cell a string");
    });
  };
  if (!obj(page)) fail("page.json: the top level must be an object");
  if (!str(page.title)) errors.push("title: required");
  optional(page.lead, "lead");
  if (!Array.isArray(page.abstract) || !page.abstract.every(str)) errors.push("abstract: a list of paragraphs");
  if (!Array.isArray(page.lanes) || page.lanes.length === 0) errors.push("lanes: at least one lane");
  const ids = new Set();
  const laneIds = new Set();
  (Array.isArray(page.lanes) ? page.lanes : []).forEach((lane, li) => {
    const at = "lanes[" + li + "]";
    if (!obj(lane)) return errors.push(at + ": must be an object");
    if (!str(lane.id) || laneIds.has(lane.id)) errors.push(at + ".id: required and unique");
    laneIds.add(lane.id);
    if (!str(lane.title)) errors.push(at + ".title: required");
    optional(lane.caption, at + ".caption");
    if (!Array.isArray(lane.nodes)) return errors.push(at + ".nodes: required");
    lane.nodes.forEach((n, ni) => {
      const nat = at + ".nodes[" + ni + "]";
      if (!obj(n)) return errors.push(nat + ": must be an object");
      if (!str(n.id) || ids.has(n.id)) errors.push(nat + ".id: required and unique in the page");
      ids.add(n.id);
      if (n.kind !== undefined && !KINDS.has(n.kind)) errors.push(nat + ".kind: one of " + [...KINDS].join(", "));
      if (!str(n.label)) errors.push(nat + ".label: required");
      if (!obj(n.hover) || !str(n.hover.text)) errors.push(nat + ".hover.text: required");
      else optional(n.hover.title, nat + ".hover.title");
      if (n.dive !== undefined) blocks(n.dive, nat + ".dive");
    });
  });
  if (!Array.isArray(page.edges)) errors.push("edges: required (may be empty)");
  (Array.isArray(page.edges) ? page.edges : []).forEach((e, i) => {
    if (!obj(e)) return errors.push("edges[" + i + "]: must be an object");
    optional(e.label, "edges[" + i + "].label");
    if (!ids.has(e.from)) errors.push("edges[" + i + "].from: no node " + JSON.stringify(e.from));
    if (!ids.has(e.to)) errors.push("edges[" + i + "].to: no node " + JSON.stringify(e.to));
  });
  if (page.deep !== undefined && !Array.isArray(page.deep)) errors.push("deep: when given, a list of sections");
  (Array.isArray(page.deep) ? page.deep : []).forEach((s, i) => {
    if (!obj(s)) return errors.push("deep[" + i + "]: must be an object");
    if (!str(s.title)) errors.push("deep[" + i + "].title: required");
    blocks(s.blocks, "deep[" + i + "].blocks");
  });
  if (errors.length) fail("page.json:\n  " + errors.join("\n  "));
}

async function bundler() {
  const fromApp = createRequire(path.join(repo, "app", "package.json"));
  let vite;
  try {
    vite = fromApp.resolve("vite/package.json");
  } catch {
    fail("vite is not in " + path.join(repo, "app", "node_modules") + ": install the app's packages first");
  }
  const entry = createRequire(vite).resolve("rolldown");
  return (await import(pathToFileURL(entry).href)).rolldown;
}

function escapeHtml(s) {
  return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

/** JSON that is safe inside a script element: no "<", and no line separators JS reads as breaks. */
function scriptJson(value) {
  const esc = (code) => "\\" + "u" + code;
  return JSON.stringify(value)
    .replace(/</g, esc("003c"))
    .replace(/\u{2028}/gu, esc("2028"))
    .replace(/\u{2029}/gu, esc("2029"));
}

const page = await readJson(path.join(pageDir, "page.json"), true);
const meta = await readJson(path.join(pageDir, "meta.json"), false);
check(page);
if (!meta) console.warn('build.mjs: no meta.json beside page.json; the index lists the page as "no meta"');

const rolldown = await bundler();
const bundle = await rolldown({
  input: path.join(kit, "engine", "explainer.ts"),
  platform: "browser",
  cwd: kit,
  logLevel: "warn",
});
const { output } = await bundle.generate({ format: "iife", minify: true });
await bundle.close();
const js = output[0].code.replace(/<\/script/gi, "<\\/script");
const css = (await readFile(path.join(kit, "engine", "explainer.css"), "utf8")).replace(/<\/style/gi, "<\\/style");

const html = [
  "<!doctype html>",
  '<html lang="en">',
  "<head>",
  '<meta charset="utf-8">',
  '<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">',
  "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; " +
    "script-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'\">",
  "<title>" + escapeHtml(meta?.title ?? page.title) + "</title>",
  "<style>" + css + "</style>",
  "</head>",
  "<body>",
  '<div id="app"></div>',
  "<noscript>This page needs JavaScript to draw its map.</noscript>",
  '<script type="application/json" id="page-data">' + scriptJson(page) + "</script>",
  "<script>" + js + "</script>",
  "</body>",
  "</html>",
  "",
].join("\n");

const out = path.join(pageDir, "index.html");
await writeFile(out, html);
console.log("build.mjs: wrote " + out + " (" + Math.round(html.length / 1024) + " KB)");
