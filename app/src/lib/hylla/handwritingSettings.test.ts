// @vitest-environment jsdom

import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it } from "vitest";
import { createHyllaClient } from "./client";

/**
 * The front end's reader of `input.handwriting`, on both legs. The IPC side
 * goes through Tauri's boundary mock, the HTTP side through a plain server on
 * a real socket, so what is absent or malformed is refused by the real client.
 * What the desktop and devserver answer is proven against each of them
 * (`src-tauri` and `crates/hylla-fe-api/tests/devserver_handwriting.rs`).
 */

const MALFORMED = [
  null,
  {},
  { keep_ink: "false" },
  { keep_ink: 0 },
  [{ keep_ink: false }],
];

afterEach(() => {
  const internals = (globalThis as Record<string, unknown>).__TAURI_INTERNALS__;
  if (typeof internals === "object" && internals !== null) clearMocks();
  delete (globalThis as Record<string, unknown>).__TAURI_INTERNALS__;
});

const overIpc = () => createHyllaClient({ transport: { kind: "tauri" } });

async function overHttp<T>(
  status: number,
  body: string,
  use: (client: ReturnType<typeof createHyllaClient>) => Promise<T>,
): Promise<{ result: T; paths: (string | undefined)[] }> {
  const paths: (string | undefined)[] = [];
  const server: Server = createServer((req, res) => {
    paths.push(req.url);
    res.writeHead(status, { "content-type": "application/json" });
    res.end(body);
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address() as AddressInfo;
  try {
    const client = createHyllaClient({
      transport: { kind: "http", baseUrl: `http://127.0.0.1:${port}` },
    });
    return { result: await use(client), paths };
  } finally {
    server.closeAllConnections();
    await new Promise((resolve) => server.close(resolve));
  }
}

describe("handwritingSettings over IPC", () => {
  it.each([true, false])("reads the declared keep_ink %s", async (keep) => {
    const asked: string[] = [];
    mockIPC((cmd) => {
      asked.push(cmd);
      return { keep_ink: keep };
    });
    await expect(overIpc().handwritingSettings()).resolves.toEqual({
      keep_ink: keep,
    });
    expect(asked).toEqual(["hylla_handwriting_settings"]);
  });

  it("carries the desktop's refusal of an absent row in its words", async () => {
    mockIPC(() => {
      throw "settings declare no `input.handwriting`";
    });
    await expect(overIpc().handwritingSettings()).rejects.toMatchObject({
      kind: "tauri",
      message: expect.stringContaining("input.handwriting"),
    });
  });

  it.each(
    MALFORMED,
  )("refuses the malformed answer %j, never a default", async (answer) => {
    mockIPC(() => answer);
    await expect(overIpc().handwritingSettings()).rejects.toMatchObject({
      kind: "decode",
      message: expect.stringContaining("input.handwriting"),
    });
  });
});

describe("handwritingSettings over HTTP", () => {
  it("reads the declaration from its route", async () => {
    const { result, paths } = await overHttp(
      200,
      '{"keep_ink":true}',
      (client) => client.handwritingSettings(),
    );
    expect(result).toEqual({ keep_ink: true });
    expect(paths).toEqual(["/handwriting_settings"]);
  });

  it("carries the route's refusal of an absent row in its words", async () => {
    const { result } = await overHttp(
      500,
      '{"error":"settings declare no `input.handwriting`"}',
      (client) => client.handwritingSettings().catch((e: unknown) => e),
    );
    expect(result).toMatchObject({
      kind: "http",
      status: 500,
      message: expect.stringContaining("input.handwriting"),
    });
  });

  it.each(
    MALFORMED,
  )("refuses the malformed answer %j, never a default", async (answer) => {
    const { result } = await overHttp(200, JSON.stringify(answer), (client) =>
      client.handwritingSettings().catch((e: unknown) => e),
    );
    expect(result).toMatchObject({
      kind: "decode",
      message: expect.stringContaining("input.handwriting"),
    });
  });
});
