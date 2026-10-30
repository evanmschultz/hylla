import { beforeEach, describe, expect, it, vi } from "vitest";
import { DEFAULT_THEME_ID, type Theme } from "./types";
import { validateTheme } from "./validateTheme";
// Transforms what `beforeEach` re-imports while collecting, where no timeout
// runs; cold, under load, it outlasts the hook's 10 s.
import "./customThemes";

type ChangedHandler = (event: { payload: unknown }) => void;

const nativeHarness = vi.hoisted(() => {
  let changedHandler: ChangedHandler | null = null;
  const unlisten = vi.fn();
  return {
    invoke:
      vi.fn<
        (command: string, args?: Record<string, unknown>) => Promise<unknown>
      >(),
    listen: vi.fn(
      async (_event: string, handler: ChangedHandler): Promise<() => void> => {
        changedHandler = handler;
        return unlisten;
      },
    ),
    unlisten,
    emitChanged(payload: unknown) {
      changedHandler?.({ payload });
    },
    reset() {
      changedHandler = null;
    },
  };
});

vi.mock("@tauri-apps/api/core", () => ({ invoke: nativeHarness.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: nativeHarness.listen }));

type Client = typeof import("./customThemes");
type DeletionReceipt = Parameters<Client["restoreCustomThemeDeletion"]>[0];
type ConflictWire = {
  index: number;
  id?: string;
  reasons: Array<"invalid-shape" | "reserved" | "duplicate">;
};

let client: Client;
let uuidSequence: number;

function theme(id: string, name = id): Theme {
  return {
    id,
    name,
    variants: { dark: { colors: { background: `#${name.length}00` } } },
  };
}

function normalizedTheme(value: Theme): Theme {
  return {
    ...value,
    variants: {
      ...value.variants,
      ...(value.variants.dark
        ? {
            dark: {
              ...value.variants.dark,
              colors: value.variants.dark.colors ?? {},
              terminal: value.variants.dark.terminal ?? {},
            },
          }
        : {}),
      ...(value.variants.light
        ? {
            light: {
              ...value.variants.light,
              colors: value.variants.light.colors ?? {},
              terminal: value.variants.light.terminal ?? {},
            },
          }
        : {}),
    },
  };
}

function snapshot(
  revision: number,
  records: unknown[] = [],
  conflicts: ConflictWire[] = [],
  selectedThemeId = "terax-default",
): Record<string, unknown> {
  const conflicted = new Set(conflicts.map(({ index }) => index));
  return {
    schemaVersion: 1,
    revision,
    replayReceiptCapacity: 256,
    ...(revision > 1
      ? { oldestReplayRevision: Math.max(2, revision - 255) }
      : {}),
    selectedThemeId,
    records: structuredClone(records),
    usableRecords: records
      .filter((_, index) => !conflicted.has(index))
      .map((record) => structuredClone(record)),
    conflicts: structuredClone(conflicts),
    migrationDiagnostics: [],
  };
}

function parseWithNegativeZero(value: unknown, key: string): unknown {
  const encoded = JSON.stringify(value);
  const positive = `"${key}":0`;
  if (!encoded.includes(positive)) throw new Error("missing zero fixture");
  return JSON.parse(encoded.replace(positive, `"${key}":-0`));
}

async function captureWithPrototypeToJson(
  prototype: object,
  descriptor: PropertyDescriptor,
  operation: () => Promise<unknown>,
): Promise<unknown> {
  const previous = Object.getOwnPropertyDescriptor(prototype, "toJSON");
  Object.defineProperty(prototype, "toJSON", {
    configurable: true,
    ...descriptor,
  });
  try {
    await operation();
    return null;
  } catch (error) {
    return error;
  } finally {
    if (previous) Object.defineProperty(prototype, "toJSON", previous);
    else Reflect.deleteProperty(prototype, "toJSON");
  }
}

async function captureWithObjectPrototypeProperties(
  descriptors: Record<string, PropertyDescriptor>,
  operation: () => Promise<unknown>,
): Promise<unknown> {
  const names = Object.getOwnPropertyNames(descriptors);
  const previous = names.map((name) => [
    name,
    Object.getOwnPropertyDescriptor(Object.prototype, name),
  ]) as Array<[string, PropertyDescriptor | undefined]>;
  for (const name of names) {
    Object.defineProperty(Object.prototype, name, {
      configurable: true,
      ...descriptors[name],
    });
  }
  try {
    await operation();
    return null;
  } catch (error) {
    return error;
  } finally {
    for (const [name, descriptor] of previous) {
      if (descriptor) {
        Object.defineProperty(Object.prototype, name, descriptor);
      } else {
        Reflect.deleteProperty(Object.prototype, name);
      }
    }
  }
}

function nullPrototypeTheme(id: string): Theme {
  const colors = Object.assign(Object.create(null), {
    background: "#000",
  });
  const dark = Object.assign(Object.create(null), { colors });
  const variants = Object.assign(Object.create(null), { dark });
  return Object.assign(Object.create(null), {
    id,
    name: id,
    variants,
  }) as Theme;
}

function requestFrom(args: Record<string, unknown> | undefined) {
  if (!args || typeof args.request !== "object" || args.request === null) {
    throw new Error("missing request");
  }
  return args.request as {
    requestId: string;
    expectedRevision: number;
    operation: unknown;
  };
}

function accepted(
  status: "committed" | "unchanged",
  requestId: string,
  revision: number,
  authoritySnapshot: Record<string, unknown>,
  extra: Record<string, unknown> = {},
): Record<string, unknown> {
  return {
    status,
    requestId,
    revision,
    snapshot: authoritySnapshot,
    repairs: [],
    delivery: { status: "delivered" },
    ...extra,
  };
}

function deletionSelectionProvenance(
  selectedThemeIdBeforeDeletion = "terax-default",
  selectedThemeIdObservedInResultSnapshot = selectedThemeIdBeforeDeletion,
  resultSnapshotRevision = 2,
) {
  return {
    selectedThemeIdBeforeDeletion,
    selectedThemeIdObservedInResultSnapshot,
    resultSnapshotRevision,
  };
}

describe("theme authority custom-theme client", () => {
  beforeEach(async () => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.resetModules();
    nativeHarness.reset();
    nativeHarness.invoke.mockReset();
    nativeHarness.listen.mockClear();
    nativeHarness.unlisten.mockClear();
    uuidSequence = 0;
    vi.stubGlobal("crypto", {
      randomUUID: vi.fn(
        () =>
          `00000000-0000-4000-8000-${(++uuidSequence).toString().padStart(12, "0")}`,
      ),
    });
    client = await import("./customThemes");
  });

  it("strictly decodes snapshots and groups optional-id conflicts", async () => {
    const reserved = theme("tokyo-night", "reserved");
    const duplicateA = theme("same-id", "first");
    const invalid = { id: 7, name: "invalid" };
    const duplicateB = theme("same-id", "second");
    const usable = theme("safe-theme");
    nativeHarness.invoke.mockResolvedValueOnce(
      snapshot(
        1,
        [reserved, duplicateA, invalid, duplicateB, usable],
        [
          { index: 0, id: "tokyo-night", reasons: ["reserved"] },
          { index: 1, id: "same-id", reasons: ["duplicate"] },
          { index: 2, reasons: ["invalid-shape"] },
          { index: 3, id: "same-id", reasons: ["duplicate"] },
        ],
      ),
    );

    await expect(client.getCustomThemeInventory()).resolves.toEqual({
      usable: [normalizedTheme(usable)],
      conflicts: [
        {
          id: "tokyo-night",
          reasons: ["reserved"],
          records: [{ index: 0, theme: reserved }],
        },
        {
          id: "same-id",
          reasons: ["duplicate"],
          records: [
            { index: 1, theme: duplicateA },
            { index: 3, theme: duplicateB },
          ],
        },
        {
          reasons: ["invalid-shape"],
          records: [{ index: 2, theme: invalid }],
        },
      ],
    });
    expect(nativeHarness.invoke).toHaveBeenCalledWith(
      "theme_authority_snapshot",
    );
  });

  it("matches Rust whitespace trimming while preserving FEFF", () => {
    const rustWhitespace =
      "\u0009\u000a\u000b\u000c\u000d\u0020\u0085\u00a0\u1680\u2000\u2001\u2002\u2003\u2004\u2005\u2006\u2007\u2008\u2009\u200a\u2028\u2029\u202f\u205f\u3000";
    const whitespaceOnly = validateTheme(
      theme("rust-whitespace", rustWhitespace),
    );
    const boundary = validateTheme(
      theme("rust-feff-boundary", `${rustWhitespace}\uFEFF${rustWhitespace}`),
    );

    expect(whitespaceOnly).toEqual({
      ok: false,
      error: "name must be a non-empty string",
    });
    expect(boundary).toMatchObject({
      ok: true,
      theme: { name: "\uFEFF" },
    });
  });

  it("accepts a declared destructive label and refuses an unknown colour", () => {
    const colors = { destructive: "#e7000b", destructiveForeground: "#ffffff" };
    const declared = validateTheme({
      id: "red-label",
      name: "Red label",
      variants: { dark: { colors } },
    });
    const unknown = validateTheme({
      id: "red-label",
      name: "Red label",
      variants: { dark: { colors: { destructiveBackground: "#ffffff" } } },
    });

    expect(declared).toMatchObject({
      ok: true,
      theme: { variants: { dark: { colors } } },
    });
    expect(unknown).toEqual({
      ok: false,
      error:
        "variants.dark.colors.destructiveBackground is not a recognized color key",
    });
  });

  it("accepts and preserves a backend-valid FEFF-only snapshot name", async () => {
    const record = theme("feff-name", "\uFEFF");
    nativeHarness.invoke.mockResolvedValueOnce(snapshot(1, [record]));

    await expect(client.loadThemeAuthoritySnapshot()).resolves.toMatchObject({
      records: [record],
      usableRecords: [{ id: "feff-name", name: "\uFEFF" }],
    });
  });

  it("never lets a late older snapshot regress the module cache", async () => {
    let resolveOld: (value: unknown) => void = () => undefined;
    let resolveNew: (value: unknown) => void = () => undefined;
    nativeHarness.invoke
      .mockReturnValueOnce(
        new Promise((resolve) => {
          resolveOld = resolve;
        }),
      )
      .mockReturnValueOnce(
        new Promise((resolve) => {
          resolveNew = resolve;
        }),
      );
    const oldLoad = client.loadThemeAuthoritySnapshot();
    const newLoad = client.loadThemeAuthoritySnapshot();
    resolveNew(snapshot(3, [theme("newer")]));
    await expect(newLoad).resolves.toMatchObject({ revision: 3 });
    resolveOld(snapshot(2, [theme("older")]));
    await expect(oldLoad).resolves.toMatchObject({
      revision: 3,
      usableRecords: [normalizedTheme(theme("newer"))],
    });
  });

  it("rejects different content claiming an installed revision", async () => {
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(2, [theme("first")]))
      .mockResolvedValueOnce(snapshot(2, [theme("different")]));

    await expect(client.loadThemeAuthoritySnapshot()).resolves.toMatchObject({
      revision: 2,
    });
    await expect(client.loadThemeAuthoritySnapshot()).rejects.toThrow(
      "different snapshots for revision 2",
    );
  });

  it("rejects equal-revision negative zero instead of equating it with zero", async () => {
    const zero = { ...theme("zero-theme"), numericMetadata: 0 };
    const negativeZeroWire = parseWithNegativeZero(
      snapshot(2, [zero]),
      "numericMetadata",
    );
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(2, [zero]))
      .mockResolvedValueOnce(negativeZeroWire);

    await expect(client.loadThemeAuthoritySnapshot()).resolves.toMatchObject({
      revision: 2,
    });
    await expect(client.loadThemeAuthoritySnapshot()).rejects.toThrow(
      "snapshot",
    );
  });

  it("normalizes usable themes while retaining exact raw Delete records", async () => {
    const raw = {
      ...theme("raw-theme"),
      author: 42,
      speculative: true,
      variants: {
        dark: {
          colors: { background: "#000" },
          terminal: { cursor: "#fff", speculative: true },
        },
      },
    };
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(1, [raw]))
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return accepted("committed", request.requestId, 2, snapshot(2));
      });

    const receipt = await client.deleteCustomTheme("raw-theme");
    expect(receipt).toEqual({
      id: "raw-theme",
      theme: {
        id: "raw-theme",
        name: "raw-theme",
        variants: {
          dark: {
            colors: { background: "#000" },
            terminal: { cursor: "#fff" },
          },
        },
      },
      record: raw,
      revision: 2,
      ...deletionSelectionProvenance(),
    });
  });

  it.each([
    {
      label: "unknown snapshot field",
      wire: { ...snapshot(1), surprise: true },
      error: "snapshot",
    },
    {
      label: "unknown conflict reason",
      wire: snapshot(
        1,
        [theme("broken")],
        [
          {
            index: 0,
            id: "broken",
            reasons: ["reserved", "future-reason"] as never,
          },
        ],
      ),
      error: "conflict",
    },
    {
      label: "missing conflict id for a string id",
      wire: snapshot(
        1,
        [theme("broken")],
        [{ index: 0, reasons: ["invalid-shape"] }],
      ),
      error: "identity",
    },
    {
      label: "usable projection mismatch",
      wire: {
        ...snapshot(1, [theme("safe")]),
        usableRecords: [theme("other")],
      },
      error: "usable-record",
    },
  ])("rejects malformed $label", async ({ wire, error }) => {
    nativeHarness.invoke.mockResolvedValueOnce(wire);
    await expect(client.loadThemeAuthoritySnapshot()).rejects.toThrow(error);
  });

  it.each([
    {
      label: "reserved conflict",
      records: [theme("tokyo-night")],
    },
    {
      label: "duplicate conflicts",
      records: [theme("duplicated"), theme("duplicated")],
    },
  ])("rejects an omitted $label", async ({ records }) => {
    nativeHarness.invoke.mockResolvedValueOnce(snapshot(1, records));

    await expect(client.loadThemeAuthoritySnapshot()).rejects.toThrow(
      "conflict classification",
    );
  });

  it("does not authorize a theme from inherited authority data", async () => {
    const wire = snapshot(1, [{}]);
    const names = ["id", "name", "variants"] as const;
    const previous = names.map((name) =>
      Object.getOwnPropertyDescriptor(Object.prototype, name),
    );
    nativeHarness.invoke.mockResolvedValueOnce(wire);

    const error = await captureWithObjectPrototypeProperties(
      {
        id: { enumerable: true, value: "prototype-theme", writable: true },
        name: { enumerable: true, value: "Prototype Theme", writable: true },
        variants: {
          enumerable: true,
          value: { dark: { colors: { background: "#000" } } },
          writable: true,
        },
      },
      () => client.loadThemeAuthoritySnapshot(),
    );

    expect(error).toBeInstanceOf(Error);
    expect((error as Error).message).toContain("conflict classification");
    for (const [index, name] of names.entries()) {
      expect(Object.getOwnPropertyDescriptor(Object.prototype, name)).toEqual(
        previous[index],
      );
    }
  });

  it("does not invoke inherited authority accessors", async () => {
    const wire = snapshot(1, [{}]);
    const names = ["id", "name", "variants"] as const;
    const previous = names.map((name) =>
      Object.getOwnPropertyDescriptor(Object.prototype, name),
    );
    let getterCalls = 0;
    const poisoned = () => {
      getterCalls += 1;
      throw new Error("inherited authority getter must not run");
    };
    nativeHarness.invoke.mockResolvedValueOnce(wire);

    const error = await captureWithObjectPrototypeProperties(
      {
        id: { enumerable: true, get: poisoned },
        name: { enumerable: true, get: poisoned },
        variants: { enumerable: true, get: poisoned },
      },
      () => client.loadThemeAuthoritySnapshot(),
    );

    expect(error).toBeInstanceOf(Error);
    expect((error as Error).message).toContain("conflict classification");
    expect(getterCalls).toBe(0);
    for (const [index, name] of names.entries()) {
      expect(Object.getOwnPropertyDescriptor(Object.prototype, name)).toEqual(
        previous[index],
      );
    }
  });

  it("rejects a JSON-parsed snapshot containing an unsafe integral value", async () => {
    const raw = {
      ...theme("unsafe-number"),
      metadata: Number.MAX_SAFE_INTEGER + 1,
    };
    const parsedWire = JSON.parse(JSON.stringify(snapshot(1, [raw])));
    nativeHarness.invoke.mockResolvedValueOnce(parsedWire);

    await expect(client.loadThemeAuthoritySnapshot()).rejects.toThrow(
      "snapshot",
    );
  });

  it("rejects transport-parsed negative zero before snapshot or Delete use", async () => {
    const raw = { ...theme("negative-zero"), numericMetadata: 0 };
    const wire = parseWithNegativeZero(snapshot(1, [raw]), "numericMetadata");
    nativeHarness.invoke.mockResolvedValue(wire);

    await expect(client.loadThemeAuthoritySnapshot()).rejects.toThrow(
      "snapshot",
    );
    await expect(client.deleteCustomTheme("negative-zero")).rejects.toThrow(
      "snapshot",
    );
  });

  it.each([
    {
      label: "lone high surrogate in a known theme string",
      record: {
        ...theme("bad-high"),
        name: `bad${String.fromCharCode(0xd800)}`,
      },
    },
    {
      label: "lone low surrogate in a known theme string",
      record: {
        ...theme("bad-low"),
        description: `bad${String.fromCharCode(0xdfff)}`,
      },
    },
    {
      label: "lone high surrogate in an unknown nested key",
      record: {
        ...theme("bad-key"),
        metadata: { [`bad${String.fromCharCode(0xd800)}`]: "value" },
      },
    },
    {
      label: "lone low surrogate in an unknown nested value",
      record: {
        ...theme("bad-value"),
        metadata: { nested: `bad${String.fromCharCode(0xdfff)}` },
      },
    },
  ])("rejects $label before any invoke", async ({ record }) => {
    await expect(client.saveCustomTheme(record)).rejects.toThrow(
      "not a JSON value",
    );
    expect(nativeHarness.invoke).not.toHaveBeenCalled();
  });

  it.each([
    {
      label: "a sparse array",
      metadata: (() => {
        const value = new Array(2);
        value[1] = "present";
        return value;
      })(),
    },
    {
      label: "an array with an extra property",
      metadata: (() => {
        const value = ["item"] as string[] & { extra?: string };
        value.extra = "dropped by JSON";
        return value;
      })(),
    },
    { label: "a Date", metadata: new Date(0) },
    { label: "a Map", metadata: new Map([["key", "value"]]) },
    {
      label: "a non-enumerable property",
      metadata: (() => {
        const value = { visible: true };
        Object.defineProperty(value, "hidden", { value: "dropped" });
        return value;
      })(),
    },
    {
      label: "an accessor property",
      metadata: (() => {
        const value = {};
        Object.defineProperty(value, "danger", {
          enumerable: true,
          get: () => {
            throw new Error("accessor must not run");
          },
        });
        return value;
      })(),
    },
    {
      label: "a symbol property",
      metadata: { [Symbol("dropped")]: "value" },
    },
    {
      label: "a cycle",
      metadata: (() => {
        const value: { self?: unknown } = {};
        value.self = value;
        return value;
      })(),
    },
  ])("rejects transport-unstable $label before any invoke", async ({
    metadata,
  }) => {
    const record = {
      ...theme("unstable-record"),
      metadata,
    } as unknown as Theme;
    await expect(client.saveCustomTheme(record)).rejects.toThrow(
      "not a JSON value",
    );
    expect(nativeHarness.invoke).not.toHaveBeenCalled();
  });

  it("accepts a normal dense nested object and array", async () => {
    const saved = {
      ...theme("dense-record"),
      metadata: {
        nested: [1, { label: "safe", values: [true, null, 0.5] }],
      },
    } as unknown as Theme;
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(1))
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return accepted(
          "committed",
          request.requestId,
          2,
          snapshot(2, [saved]),
        );
      });

    await expect(client.saveCustomTheme(saved)).resolves.toMatchObject({
      status: "committed",
      revision: 2,
    });
    expect(
      requestFrom(nativeHarness.invoke.mock.calls[1][1]).operation,
    ).toEqual({ kind: "upsert", record: saved });
  });

  it.each([
    {
      label: "Delete high surrogate",
      run: () =>
        client.deleteCustomTheme(`delete-${String.fromCharCode(0xd800)}`),
    },
    {
      label: "Delete low surrogate",
      run: () =>
        client.deleteCustomTheme(`delete-${String.fromCharCode(0xdfff)}`),
    },
    {
      label: "Select high surrogate",
      run: () =>
        client.selectAuthoritativeTheme(
          `select-${String.fromCharCode(0xd800)}`,
        ),
    },
    {
      label: "Select low surrogate",
      run: () =>
        client.selectAuthoritativeTheme(
          `select-${String.fromCharCode(0xdfff)}`,
        ),
    },
  ])("rejects $label before snapshot or mutation invoke", async ({ run }) => {
    await expect(run()).rejects.toThrow("not portable JSON");
    expect(nativeHarness.invoke).not.toHaveBeenCalled();
  });

  it("rejects a malformed-surrogate snapshot record after its read", async () => {
    const raw = {
      ...theme("snapshot-surrogate"),
      metadata: { nested: "SURROGATE_SENTINEL" },
    };
    const encoded = JSON.stringify(snapshot(1, [raw]))
      .split("SURROGATE_SENTINEL")
      .join("bad\\ud800");
    const wire = JSON.parse(encoded);
    nativeHarness.invoke.mockResolvedValueOnce(wire);

    await expect(client.loadThemeAuthoritySnapshot()).rejects.toThrow(
      "snapshot",
    );
    expect(nativeHarness.invoke).toHaveBeenCalledTimes(1);
    expect(nativeHarness.invoke).toHaveBeenCalledWith(
      "theme_authority_snapshot",
    );
  });

  it("accepts a JSON-parsed normal surrogate pair", async () => {
    const emoji = JSON.parse('"\\ud83d\\ude00"') as string;
    const saved = { ...theme("emoji-theme"), name: emoji };
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(1))
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return accepted(
          "committed",
          request.requestId,
          2,
          snapshot(2, [saved]),
        );
      });

    await expect(client.saveCustomTheme(saved)).resolves.toMatchObject({
      status: "committed",
      revision: 2,
    });
    expect(nativeHarness.invoke).toHaveBeenCalledTimes(2);
  });

  it("loads and installs a conflict snapshot, then fails actionably", async () => {
    const candidate = theme("candidate");
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(1))
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return {
          status: "conflict",
          requestId: request.requestId,
          expectedRevision: 1,
          currentRevision: 2,
          snapshot: snapshot(2, [theme("concurrent")]),
        };
      })
      .mockResolvedValueOnce(snapshot(1));

    await expect(client.saveCustomTheme(candidate)).rejects.toThrow(
      "changed from revision 1 to 2",
    );
    await expect(client.loadThemeAuthoritySnapshot()).resolves.toMatchObject({
      revision: 2,
      usableRecords: [theme("concurrent")],
    });
  });

  it("rejects an impossible Conflict whose revisions are equal", async () => {
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(1))
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return {
          status: "conflict",
          requestId: request.requestId,
          expectedRevision: 1,
          currentRevision: 1,
          snapshot: snapshot(1),
        };
      });

    await expect(client.saveCustomTheme(theme("candidate"))).rejects.toThrow(
      "conflict response",
    );
  });

  it.each([
    {
      label: "Object.prototype data property during Save",
      prototype: Object.prototype,
      descriptor: {
        value: () => ({ replaced: true }),
        writable: true,
      },
      run: () => client.saveCustomTheme(theme("polluted-save")),
    },
    {
      label: "Object.prototype accessor during Delete",
      prototype: Object.prototype,
      descriptor: {
        get: () => {
          throw new Error("inherited getter must not run");
        },
      },
      run: () => client.deleteCustomTheme("polluted-delete"),
    },
    {
      label: "Object.prototype data property during Select",
      prototype: Object.prototype,
      descriptor: {
        value: () => ({ replaced: true }),
        writable: true,
      },
      run: () => client.selectAuthoritativeTheme("terax-default"),
    },
    {
      label: "Object.prototype accessor during Repair",
      prototype: Object.prototype,
      descriptor: {
        get: () => {
          throw new Error("inherited getter must not run");
        },
      },
      run: () => client.repairCustomThemeIdentityConflicts(),
    },
    {
      label: "Array.prototype data property",
      prototype: Array.prototype,
      descriptor: {
        value: () => ["replaced"],
        writable: true,
      },
      run: () =>
        client.saveCustomTheme({
          ...theme("polluted-array-data"),
          metadata: [],
        } as unknown as Theme),
    },
    {
      label: "Array.prototype accessor",
      prototype: Array.prototype,
      descriptor: {
        get: () => {
          throw new Error("inherited getter must not run");
        },
      },
      run: () =>
        client.saveCustomTheme({
          ...theme("polluted-array-accessor"),
          metadata: [],
        } as unknown as Theme),
    },
    {
      label: "Object.prototype pollution after null-prototype source",
      prototype: Object.prototype,
      descriptor: {
        value: () => ({ replaced: true }),
        writable: true,
      },
      run: () => client.saveCustomTheme(nullPrototypeTheme("null-source")),
    },
  ])("rejects $label (case %#) before invoke and restores it", async ({
    prototype,
    descriptor,
    run,
  }) => {
    const previous = Object.getOwnPropertyDescriptor(prototype, "toJSON");
    const error = await captureWithPrototypeToJson(prototype, descriptor, run);
    expect(error).toBeInstanceOf(Error);
    expect((error as Error).message).toContain("portable JSON");
    expect(Object.getOwnPropertyDescriptor(prototype, "toJSON")).toEqual(
      previous,
    );
    expect(nativeHarness.invoke).not.toHaveBeenCalled();
  });

  it.each([
    {
      label: "migration snapshot without receipts",
      initialRevision: 1,
      replayRevision: 1,
      currentRevision: 1,
    },
    {
      label: "receipt evicted from the bounded suffix",
      initialRevision: 499,
      replayRevision: 2,
      currentRevision: 500,
    },
  ])("rejects replay from $label before installing its snapshot", async ({
    initialRevision,
    replayRevision,
    currentRevision,
  }) => {
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(initialRevision))
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return {
          status: "replayed",
          requestId: request.requestId,
          revision: replayRevision,
          originalOutcome: "committed",
          snapshot: snapshot(currentRevision, [theme("impossible")]),
          repairs: [],
          delivery: { status: "delivered" },
        };
      })
      .mockResolvedValueOnce(snapshot(initialRevision));

    await expect(client.saveCustomTheme(theme("candidate"))).rejects.toThrow(
      "accepted mutation revision",
    );
    await expect(client.loadThemeAuthoritySnapshot()).resolves.toMatchObject({
      revision: initialRevision,
    });
  });

  it("rejects a fresh accepted response that skips the next revision", async () => {
    const saved = theme("future-fresh");
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(1))
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return accepted(
          "committed",
          request.requestId,
          3,
          snapshot(3, [saved]),
        );
      })
      .mockResolvedValueOnce(snapshot(1));

    await expect(client.saveCustomTheme(saved)).rejects.toThrow(
      "accepted mutation revision",
    );
    await expect(client.loadThemeAuthoritySnapshot()).resolves.toMatchObject({
      revision: 1,
      records: [],
    });
  });

  it("rejects a lost-response replay with a future receipt revision", async () => {
    vi.useFakeTimers();
    const saved = theme("future-replay");
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(1))
      .mockImplementationOnce(async () => {
        throw new Error("lost response");
      })
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return {
          status: "replayed",
          requestId: request.requestId,
          revision: 3,
          originalOutcome: "committed",
          snapshot: snapshot(3, [saved]),
          repairs: [],
          delivery: { status: "delivered" },
        };
      })
      .mockResolvedValueOnce(snapshot(1));

    const pending = client.saveCustomTheme(saved);
    const rejection = expect(pending).rejects.toThrow(
      "accepted mutation revision",
    );
    await vi.advanceTimersByTimeAsync(100);
    await rejection;
    await expect(client.loadThemeAuthoritySnapshot()).resolves.toMatchObject({
      revision: 1,
      records: [],
    });
  });

  it("refuses to mutate when the authority revision cannot advance safely", async () => {
    nativeHarness.invoke.mockResolvedValueOnce(
      snapshot(Number.MAX_SAFE_INTEGER),
    );

    await expect(
      client.saveCustomTheme(theme("revision-overflow")),
    ).rejects.toThrow("cannot be advanced within portable JSON");
    expect(nativeHarness.invoke).toHaveBeenCalledTimes(1);
  });

  it("replays a transport-lost mutation with one stable request id", async () => {
    vi.useFakeTimers();
    const saved = theme("saved-theme");
    const captured: { firstRequest?: ReturnType<typeof requestFrom> } = {};
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(1))
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        captured.firstRequest = request;
        (
          request.operation as {
            record: { name: string };
          }
        ).record.name = "transport-mutated";
        throw new Error("lost response");
      })
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return {
          status: "replayed",
          requestId: request.requestId,
          revision: 2,
          originalOutcome: "committed",
          snapshot: snapshot(2, [saved]),
          repairs: [],
          delivery: { status: "delivered" },
        };
      });

    const pending = client.saveCustomTheme(saved);
    await vi.advanceTimersByTimeAsync(100);
    await expect(pending).resolves.toMatchObject({
      status: "replayed",
      revision: 2,
    });
    const replayRequest = requestFrom(nativeHarness.invoke.mock.calls[2][1]);
    const firstRequest = captured.firstRequest;
    if (!firstRequest) throw new Error("first mutation attempt was not sent");
    expect(replayRequest).not.toBe(firstRequest);
    expect(replayRequest.requestId).toBe(firstRequest.requestId);
    expect(replayRequest.expectedRevision).toBe(firstRequest.expectedRevision);
    expect(firstRequest.operation).toEqual({
      kind: "upsert",
      record: { ...saved, name: "transport-mutated" },
    });
    expect(replayRequest.operation).toEqual({
      kind: "upsert",
      record: saved,
    });
  });

  it("keeps 3+ Retryable attempts pending with one id until replay resolves", async () => {
    vi.useFakeTimers();
    const saved = theme("saved");
    let mutationAttempts = 0;
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(1))
      .mockImplementation(async (_command, args) => {
        const request = requestFrom(args);
        mutationAttempts += 1;
        if (mutationAttempts === 5) {
          return {
            status: "replayed",
            requestId: request.requestId,
            revision: 2,
            originalOutcome: "committed",
            snapshot: snapshot(2, [saved]),
            repairs: [],
            delivery: { status: "delivered" },
          };
        }
        return {
          status: "retryable",
          requestId: request.requestId,
          message: "authority busy",
        };
      });

    const pending = client.saveCustomTheme(saved);
    await vi.advanceTimersByTimeAsync(1_500);
    await expect(pending).resolves.toMatchObject({
      status: "replayed",
      revision: 2,
    });
    const requests = nativeHarness.invoke.mock.calls
      .slice(1)
      .map(([, args]) => requestFrom(args).requestId);
    expect(requests).toHaveLength(5);
    expect(new Set(requests).size).toBe(1);
  });

  it("publishes a missing delete receipt and returns null", async () => {
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(1))
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return accepted("unchanged", request.requestId, 2, snapshot(2));
      });

    await expect(client.deleteCustomTheme("missing-theme")).resolves.toBeNull();
    expect(requestFrom(nativeHarness.invoke.mock.calls[1][1])).toMatchObject({
      expectedRevision: 1,
      operation: { kind: "delete", themeId: "missing-theme" },
    });
  });

  it.each([
    {
      label: "preserves another selected custom theme",
      selectedBefore: "other-theme",
      beforeRecords: [theme("target"), theme("other-theme")],
      resultRecords: [theme("other-theme")],
      selectedObserved: "other-theme",
    },
    {
      label: "falls back when deleting the selected theme",
      selectedBefore: "target",
      beforeRecords: [theme("target")],
      resultRecords: [],
      selectedObserved: DEFAULT_THEME_ID,
    },
  ])("receipts authority selection and $label", async ({
    selectedBefore,
    beforeRecords,
    resultRecords,
    selectedObserved,
  }) => {
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(1, beforeRecords, [], selectedBefore))
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return accepted(
          "committed",
          request.requestId,
          2,
          snapshot(2, resultRecords, [], selectedObserved),
        );
      });

    await expect(client.deleteCustomTheme("target")).resolves.toMatchObject({
      selectedThemeIdBeforeDeletion: selectedBefore,
      selectedThemeIdObservedInResultSnapshot: selectedObserved,
      resultSnapshotRevision: 2,
    });
  });

  it("rejects inconsistent selection in an exact deletion snapshot", async () => {
    const target = theme("target");
    const other = theme("other-theme");
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(1, [target], [], "target"))
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return accepted(
          "committed",
          request.requestId,
          2,
          snapshot(2, [other], [], "other-theme"),
        );
      })
      .mockResolvedValueOnce(snapshot(1, [target], [], "target"));

    await expect(client.deleteCustomTheme("target")).rejects.toThrow(
      "inconsistent exact deletion snapshot",
    );
    await expect(client.loadThemeAuthoritySnapshot()).resolves.toMatchObject({
      revision: 1,
      selectedThemeId: "target",
    });
  });

  it.each([
    {
      label: "retains the deleted target",
      resultRecords: [
        theme("left-theme"),
        theme("target"),
        theme("right-theme"),
      ],
    },
    {
      label: "reorders the surviving raw records",
      resultRecords: [theme("right-theme"), theme("left-theme")],
    },
    {
      label: "changes a surviving raw record",
      resultRecords: [
        { ...theme("left-theme"), metadata: "changed" },
        theme("right-theme"),
      ],
    },
  ])("rejects an exact committed delete that $label", async ({
    resultRecords,
  }) => {
    const beforeRecords = [
      theme("left-theme"),
      theme("target"),
      theme("right-theme"),
    ];
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(1, beforeRecords))
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return accepted(
          "committed",
          request.requestId,
          2,
          snapshot(2, resultRecords),
        );
      })
      .mockResolvedValueOnce(snapshot(1, beforeRecords));

    await expect(client.deleteCustomTheme("target")).rejects.toThrow(
      "inconsistent exact deletion snapshot",
    );
    await expect(client.loadThemeAuthoritySnapshot()).resolves.toMatchObject({
      revision: 1,
      records: beforeRecords,
    });
  });

  it("rejects repairs attached to a delete receipt", async () => {
    const target = theme("target");
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(1, [target]))
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return accepted("committed", request.requestId, 2, snapshot(2), {
          repairs: [{ index: 0, from: "target", to: "target-custom" }],
        });
      });

    await expect(client.deleteCustomTheme("target")).rejects.toThrow(
      "inconsistent deletion repairs",
    );
  });

  it("rejects an exact unchanged delete that changes authority state", async () => {
    const existing = theme("existing-theme");
    const intruder = theme("intruder-theme");
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(1, [existing], [], "existing-theme"))
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return accepted(
          "unchanged",
          request.requestId,
          2,
          snapshot(2, [intruder], [], "intruder-theme"),
        );
      })
      .mockResolvedValueOnce(snapshot(1, [existing], [], "existing-theme"));

    await expect(client.deleteCustomTheme("missing-theme")).rejects.toThrow(
      "inconsistent exact deletion snapshot",
    );
    await expect(client.loadThemeAuthoritySnapshot()).resolves.toMatchObject({
      revision: 1,
      records: [existing],
      selectedThemeId: "existing-theme",
    });
  });

  it("restores a deletion only by upserting its exact theme at its revision", async () => {
    const target = theme("target", "Exact target");
    const concurrent = theme("concurrent");
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(1, [target]))
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return accepted("committed", request.requestId, 2, snapshot(2));
      })
      .mockResolvedValueOnce(snapshot(2))
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return {
          status: "conflict",
          requestId: request.requestId,
          expectedRevision: 2,
          currentRevision: 3,
          snapshot: snapshot(3, [concurrent]),
        };
      });

    const receipt = await client.deleteCustomTheme("target");
    expect(receipt).toEqual({
      id: "target",
      theme: normalizedTheme(target),
      record: target,
      revision: 2,
      ...deletionSelectionProvenance(),
    });
    if (!receipt) throw new Error("missing deletion receipt");
    await expect(client.restoreCustomThemeDeletion(receipt)).rejects.toThrow(
      "changed from revision 2 to 3",
    );
    expect(requestFrom(nativeHarness.invoke.mock.calls[3][1])).toEqual({
      requestId: "00000000-0000-4000-8000-000000000002",
      expectedRevision: 2,
      operation: { kind: "upsert", record: target },
    });
  });

  it.each([
    "missing restored id",
    "changed restored raw record",
    "unchanged outcome",
    "attached repairs",
  ])("rejects exact restoration with %s before changing the cache", async (label) => {
    const target = theme("restore-target");
    const existing = theme("existing-theme");
    const authorityBefore = snapshot(2, [existing]);
    const receipt: DeletionReceipt = {
      id: target.id,
      theme: normalizedTheme(target),
      record: target as unknown as DeletionReceipt["record"],
      revision: 2,
      ...deletionSelectionProvenance(),
    };
    nativeHarness.invoke
      .mockResolvedValueOnce(authorityBefore)
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        if (label === "missing restored id") {
          return accepted("committed", request.requestId, 3, snapshot(3));
        }
        if (label === "changed restored raw record") {
          return accepted(
            "committed",
            request.requestId,
            3,
            snapshot(3, [{ ...target, metadata: "changed" }]),
          );
        }
        if (label === "unchanged outcome") {
          return accepted(
            "unchanged",
            request.requestId,
            3,
            snapshot(3, [target]),
          );
        }
        return accepted(
          "committed",
          request.requestId,
          3,
          snapshot(3, [target]),
          {
            repairs: [{ index: 0, from: target.id, to: `${target.id}-custom` }],
          },
        );
      })
      .mockResolvedValueOnce(authorityBefore);

    await expect(client.restoreCustomThemeDeletion(receipt)).rejects.toThrow(
      "restoration",
    );
    await expect(client.loadThemeAuthoritySnapshot()).resolves.toMatchObject({
      revision: 2,
      records: [existing],
    });
  });

  it("accepts an exact append-only restore with preserved selection", async () => {
    const left = theme("left-theme");
    const right = theme("right-theme");
    const target = theme("restore-target");
    const receipt: DeletionReceipt = {
      id: target.id,
      theme: normalizedTheme(target),
      record: target as unknown as DeletionReceipt["record"],
      revision: 2,
      ...deletionSelectionProvenance("left-theme", "left-theme"),
    };
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(2, [left, right], [], "left-theme"))
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return accepted(
          "committed",
          request.requestId,
          3,
          snapshot(3, [left, right, target], [], "left-theme"),
        );
      });

    await expect(
      client.restoreCustomThemeDeletion(receipt),
    ).resolves.toBeUndefined();
  });

  it.each([
    {
      label: "drops a survivor",
      resultRecords: [theme("left-theme"), theme("restore-target")],
      selectedThemeId: "left-theme",
    },
    {
      label: "changes a survivor",
      resultRecords: [
        { ...theme("left-theme"), metadata: "changed" },
        theme("right-theme"),
        theme("restore-target"),
      ],
      selectedThemeId: "left-theme",
    },
    {
      label: "reorders survivors",
      resultRecords: [
        theme("right-theme"),
        theme("left-theme"),
        theme("restore-target"),
      ],
      selectedThemeId: "left-theme",
    },
    {
      label: "changes selection",
      resultRecords: [
        theme("left-theme"),
        theme("right-theme"),
        theme("restore-target"),
      ],
      selectedThemeId: "right-theme",
    },
  ])("rejects an exact restore that $label", async ({
    resultRecords,
    selectedThemeId,
  }) => {
    const left = theme("left-theme");
    const right = theme("right-theme");
    const target = theme("restore-target");
    const before = snapshot(2, [left, right], [], "left-theme");
    const receipt: DeletionReceipt = {
      id: target.id,
      theme: normalizedTheme(target),
      record: target as unknown as DeletionReceipt["record"],
      revision: 2,
      ...deletionSelectionProvenance("left-theme", "left-theme"),
    };
    nativeHarness.invoke
      .mockResolvedValueOnce(before)
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return accepted(
          "committed",
          request.requestId,
          3,
          snapshot(3, resultRecords, [], selectedThemeId),
        );
      })
      .mockResolvedValueOnce(before);

    await expect(client.restoreCustomThemeDeletion(receipt)).rejects.toThrow(
      "inconsistent exact restoration snapshot",
    );
    await expect(client.loadThemeAuthoritySnapshot()).resolves.toMatchObject({
      revision: 2,
      records: [left, right],
      selectedThemeId: "left-theme",
    });
  });

  it.each([
    {
      label: "the target is already present",
      before: snapshot(2, [theme("restore-target")]),
    },
    {
      label: "the observed selection does not match",
      before: snapshot(2, [theme("left-theme")], [], "left-theme"),
    },
    {
      label: "the authority revision has advanced",
      before: snapshot(3),
    },
  ])("rejects restore before mutation when $label", async ({ before }) => {
    const target = theme("restore-target");
    const receipt: DeletionReceipt = {
      id: target.id,
      theme: normalizedTheme(target),
      record: target as unknown as DeletionReceipt["record"],
      revision: 2,
      ...deletionSelectionProvenance(),
    };
    nativeHarness.invoke.mockResolvedValueOnce(before);

    await expect(client.restoreCustomThemeDeletion(receipt)).rejects.toThrow(
      "no longer matches the restore authority",
    );
    expect(nativeHarness.invoke).toHaveBeenCalledTimes(1);
  });

  it("rejects a newer-observed deletion receipt before any authority call", async () => {
    const target = theme("restore-target");
    const receipt: DeletionReceipt = {
      id: target.id,
      theme: normalizedTheme(target),
      record: target as unknown as DeletionReceipt["record"],
      revision: 2,
      ...deletionSelectionProvenance("terax-default", "later-selection", 3),
    };

    await expect(client.restoreCustomThemeDeletion(receipt)).rejects.toThrow(
      "no longer matches the restore authority",
    );
    expect(nativeHarness.invoke).not.toHaveBeenCalled();
  });

  it("accepts a lost-response restore replay observed at a newer snapshot", async () => {
    vi.useFakeTimers();
    const target = theme("restore-replay");
    const receipt: DeletionReceipt = {
      id: target.id,
      theme: normalizedTheme(target),
      record: target as unknown as DeletionReceipt["record"],
      revision: 2,
      ...deletionSelectionProvenance(),
    };
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(2))
      .mockImplementationOnce(async () => {
        throw new Error("lost response");
      })
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return {
          status: "replayed",
          requestId: request.requestId,
          revision: 3,
          originalOutcome: "committed",
          snapshot: snapshot(4),
          repairs: [],
          delivery: { status: "delivered" },
        };
      });

    const pending = client.restoreCustomThemeDeletion(receipt);
    await vi.advanceTimersByTimeAsync(100);
    await expect(pending).resolves.toBeUndefined();
    const requests = nativeHarness.invoke.mock.calls
      .slice(1)
      .map(([, args]) => requestFrom(args));
    expect(requests).toHaveLength(2);
    expect(requests[1].requestId).toBe(requests[0].requestId);
    expect(requests[1].operation).toEqual({
      kind: "upsert",
      record: target,
    });
  });

  it("rejects an unsafe integral value in an exact restore receipt", async () => {
    const target = theme("unsafe-receipt");
    const parsedRecord = JSON.parse(
      JSON.stringify({
        ...target,
        metadata: Number.MAX_SAFE_INTEGER + 1,
      }),
    );
    const receipt: DeletionReceipt = {
      id: target.id,
      theme: normalizedTheme(target),
      record: parsedRecord as unknown as DeletionReceipt["record"],
      revision: 2,
      ...deletionSelectionProvenance(),
    };

    await expect(client.restoreCustomThemeDeletion(receipt)).rejects.toThrow(
      "receipt record is invalid",
    );
    expect(nativeHarness.invoke).not.toHaveBeenCalled();
  });

  it("rejects transport-parsed negative zero in an exact restore receipt", async () => {
    const target = theme("negative-zero-receipt");
    const parsedRecord = parseWithNegativeZero(
      { ...target, numericMetadata: 0 },
      "numericMetadata",
    );
    const receipt: DeletionReceipt = {
      id: target.id,
      theme: normalizedTheme(target),
      record: parsedRecord as DeletionReceipt["record"],
      revision: 2,
      ...deletionSelectionProvenance(),
    };

    await expect(client.restoreCustomThemeDeletion(receipt)).rejects.toThrow(
      "receipt record is invalid",
    );
    expect(nativeHarness.invoke).not.toHaveBeenCalled();
  });

  it("rejects malformed-surrogate keys in an exact restore receipt", async () => {
    const target = theme("surrogate-receipt");
    const receipt: DeletionReceipt = {
      id: target.id,
      theme: normalizedTheme(target),
      record: {
        ...target,
        metadata: { [`bad${String.fromCharCode(0xdfff)}`]: "value" },
      } as unknown as DeletionReceipt["record"],
      revision: 2,
      ...deletionSelectionProvenance(),
    };

    await expect(client.restoreCustomThemeDeletion(receipt)).rejects.toThrow(
      "receipt record is invalid",
    );
    expect(nativeHarness.invoke).not.toHaveBeenCalled();
  });

  it.each([
    {
      label: "unsafe pre-delete selection",
      selection: deletionSelectionProvenance("Unsafe Theme"),
    },
    {
      label: "inconsistent exact-revision selection",
      selection: deletionSelectionProvenance("selection-before", "other-theme"),
    },
  ])("rejects $label in a restore receipt", async ({ selection }) => {
    const target = theme("selection-receipt");
    const receipt: DeletionReceipt = {
      id: target.id,
      theme: normalizedTheme(target),
      record: target as unknown as DeletionReceipt["record"],
      revision: 2,
      ...selection,
    };

    await expect(client.restoreCustomThemeDeletion(receipt)).rejects.toThrow(
      "receipt identity is invalid",
    );
    expect(nativeHarness.invoke).not.toHaveBeenCalled();
  });

  it("rejects a forged normalized theme projection in a restore receipt", async () => {
    const target = theme("forged-projection");
    const receipt: DeletionReceipt = {
      id: target.id,
      theme: normalizedTheme({ ...target, name: "Forged projection" }),
      record: target as unknown as DeletionReceipt["record"],
      revision: 2,
      ...deletionSelectionProvenance(),
    };

    await expect(client.restoreCustomThemeDeletion(receipt)).rejects.toThrow(
      "receipt theme is invalid",
    );
    expect(nativeHarness.invoke).not.toHaveBeenCalled();
  });

  it("rejects a receipt theme accessor without invoking it", async () => {
    const target = theme("accessor-projection");
    const projected = normalizedTheme(target);
    let getterCalls = 0;
    Object.defineProperty(projected, "name", {
      enumerable: true,
      get: () => {
        getterCalls += 1;
        throw new Error("receipt theme getter must not run");
      },
    });
    const receipt: DeletionReceipt = {
      id: target.id,
      theme: projected,
      record: target as unknown as DeletionReceipt["record"],
      revision: 2,
      ...deletionSelectionProvenance(),
    };

    await expect(client.restoreCustomThemeDeletion(receipt)).rejects.toThrow(
      "receipt theme is invalid",
    );
    expect(getterCalls).toBe(0);
    expect(nativeHarness.invoke).not.toHaveBeenCalled();
  });

  it("receipts a newer authoritative selection after a lost-response replay", async () => {
    vi.useFakeTimers();
    const target = theme("target");
    const later = theme("later-selection");
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(1, [target], [], "target"))
      .mockImplementationOnce(async () => {
        throw new Error("lost response");
      })
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return {
          status: "replayed",
          requestId: request.requestId,
          revision: 2,
          originalOutcome: "committed",
          snapshot: snapshot(3, [target, later], [], "later-selection"),
          repairs: [],
          delivery: { status: "delivered" },
        };
      });

    const pending = client.deleteCustomTheme("target");
    await vi.advanceTimersByTimeAsync(100);
    await expect(pending).resolves.toEqual({
      id: "target",
      theme: normalizedTheme(target),
      record: target,
      revision: 2,
      ...deletionSelectionProvenance("target", "later-selection", 3),
    });
  });

  it("returns authoritative repairs without rebuilding inventory locally", async () => {
    const duplicateA = theme("duplicate", "first");
    const duplicateB = theme("duplicate", "second");
    const repairedB = { ...duplicateB, id: "duplicate-custom" };
    const conflicts: ConflictWire[] = [
      { index: 0, id: "duplicate", reasons: ["duplicate"] },
      { index: 1, id: "duplicate", reasons: ["duplicate"] },
    ];
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(1, [duplicateA, duplicateB], conflicts))
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return accepted(
          "committed",
          request.requestId,
          2,
          snapshot(2, [duplicateA, repairedB]),
          {
            repairs: [{ index: 1, from: "duplicate", to: "duplicate-custom" }],
          },
        );
      });

    await expect(client.repairCustomThemeIdentityConflicts()).resolves.toEqual({
      repairs: [{ index: 1, from: "duplicate", to: "duplicate-custom" }],
    });
    expect(
      requestFrom(nativeHarness.invoke.mock.calls[1][1]).operation,
    ).toEqual({ kind: "repairIds" });
  });

  it("exposes Select through the shared CAS mutation client", async () => {
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(1))
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return accepted("unchanged", request.requestId, 2, snapshot(2));
      });

    await expect(
      client.selectAuthoritativeTheme("terax-default"),
    ).resolves.toMatchObject({
      status: "unchanged",
      revision: 2,
    });
    expect(requestFrom(nativeHarness.invoke.mock.calls[1][1])).toMatchObject({
      expectedRevision: 1,
      operation: { kind: "select", themeId: "terax-default" },
    });
  });

  it("reports post-commit diagnostics without rejecting durable state", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    const saved = theme("saved");
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(1))
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return accepted(
          "committed",
          request.requestId,
          2,
          snapshot(2, [saved]),
          {
            delivery: { status: "failed", message: "window unavailable" },
            maintenanceMessage: "compaction deferred",
          },
        );
      });

    await expect(client.saveCustomTheme(saved)).resolves.toMatchObject({
      status: "committed",
      revision: 2,
    });
    expect(warn).toHaveBeenCalledTimes(2);
  });

  it("rejects malformed mutation responses instead of accepting state", async () => {
    nativeHarness.invoke
      .mockResolvedValueOnce(snapshot(1))
      .mockImplementationOnce(async (_command, args) => {
        const request = requestFrom(args);
        return {
          status: "committed",
          requestId: request.requestId,
          revision: 2,
          snapshot: snapshot(2, [theme("saved")]),
          repairs: [],
          delivery: { status: "delivered" },
          unknown: true,
        };
      });

    await expect(client.saveCustomTheme(theme("saved"))).rejects.toThrow(
      "accepted mutation",
    );
  });

  it("subscribes only to valid versioned authority events", async () => {
    const callback = vi.fn();
    const error = vi
      .spyOn(console, "error")
      .mockImplementation(() => undefined);
    const unlisten = await client.onCustomThemesChange(callback);
    expect(nativeHarness.listen).toHaveBeenCalledWith(
      "hylla://theme-authority-changed",
      expect.any(Function),
    );

    nativeHarness.emitChanged({
      schemaVersion: 1,
      requestId: "00000000-0000-4000-8000-000000000001",
      revision: 2,
      outcome: "committed",
    });
    nativeHarness.emitChanged({
      schemaVersion: 1,
      requestId: "00000000-0000-4000-8000-000000000001",
      revision: 2,
      outcome: "future",
    });
    expect(callback).toHaveBeenCalledTimes(1);
    expect(error).toHaveBeenCalledTimes(1);

    unlisten();
    expect(nativeHarness.unlisten).toHaveBeenCalledTimes(1);
  });

  it("retains local authorization helpers without any legacy storage", () => {
    const impostor = theme("tokyo-night", "impostor");
    expect(
      client.resolveAuthorizedTheme("tokyo-night", [impostor]).name,
    ).not.toBe("impostor");
    expect(() => client.assertCustomThemeIdNotReserved("tokyo-night")).toThrow(
      "reserved by a built-in theme",
    );
  });
});
