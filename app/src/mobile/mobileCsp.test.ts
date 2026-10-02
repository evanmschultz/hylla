import { readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";

const CONF = path.resolve(
  __dirname,
  "../../../mobile/src-tauri/tauri.conf.json",
);

function directive(csp: string, name: string): string[] | null {
  for (const part of csp.split(";")) {
    const [head, ...sources] = part.trim().split(/\s+/);
    if (head === name) return sources;
  }
  return null;
}

describe("phone webview keyboard", () => {
  // WKWebView puts its own previous / next / done bar over the keyboard for
  // every field. The app's strip already closes the keyboard, so the bar is a
  // row of the screen spent twice.
  it("every window turns the system's form bar off", () => {
    const conf = JSON.parse(readFileSync(CONF, "utf8")) as {
      app: {
        windows: { label: string; disableInputAccessoryView?: boolean }[];
      };
    };
    expect(
      conf.app.windows.map((w) => [w.label, w.disableInputAccessoryView]),
    ).toEqual([["main", true]]);
  });
});

describe("phone webview CSP", () => {
  // The native link carries every desktop socket, so a webview network
  // source could only be a path around the Noise seal.
  it("the mobile CSP connect-src admits no ws: or http: source", () => {
    const conf = JSON.parse(readFileSync(CONF, "utf8")) as {
      app: { security: { csp: string; devCsp?: string } };
    };
    const { csp, devCsp } = conf.app.security;
    const connect = directive(csp, "connect-src");
    const network = (connect ?? []).filter((s) =>
      /^(ws|wss|http|https):/i.test(s),
    );

    expect({
      connect,
      network,
      defaultSrc: directive(csp, "default-src"),
      devCsp,
    }).toEqual({
      connect: ["'self'", "ipc:"],
      network: [],
      defaultSrc: ["'self'"],
      devCsp: undefined,
    });
  });

  // A card's image attachments arrive as bytes and show from blob: URLs the
  // page mints itself; without blob: the phone shows only the file name.
  // Nothing else gains a source, and no other directive admits blob:.
  it("images admit the page's own blob: URLs and nothing wider", () => {
    const conf = JSON.parse(readFileSync(CONF, "utf8")) as {
      app: { security: { csp: string } };
    };
    const { csp } = conf.app.security;
    expect(directive(csp, "img-src")).toEqual(["'self'", "data:", "blob:"]);
    const others = csp
      .split(";")
      .map((p) => p.trim())
      .filter((p) => !p.startsWith("img-src"));
    expect(others.filter((p) => /\bblob:/.test(p))).toEqual([]);
    expect(directive(csp, "object-src")).toEqual(["'none'"]);
  });
});
