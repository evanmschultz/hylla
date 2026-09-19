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
});
