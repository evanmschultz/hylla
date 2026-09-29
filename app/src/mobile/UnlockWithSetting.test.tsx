// @vitest-environment jsdom

import { readFileSync } from "node:fs";
import path from "node:path";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const store = vi.hoisted(() => ({
  opened: [] as string[],
  values: {} as Record<string, unknown>,
  saved: {} as Record<string, unknown>,
  calls: [] as string[],
  unreadable: false,
  unsavable: false,
}));

vi.mock("@tauri-apps/plugin-store", () => ({
  LazyStore: class {
    constructor(file: string) {
      store.opened.push(file);
    }
    async get(key: string) {
      store.calls.push(`get ${key}`);
      if (store.unreadable) throw new Error("store unavailable");
      return store.values[key];
    }
    async set(key: string, value: unknown) {
      store.calls.push(`set ${key}`);
      store.values[key] = value;
    }
    async save() {
      store.calls.push("save");
      if (store.unsavable) throw new Error("disk full");
      store.saved = { ...store.values };
    }
  },
}));

import {
  UNLOCK_KEY,
  UNLOCK_METHODS,
  UNLOCK_NOTE,
  UnlockWithSetting,
} from "./UnlockWithSetting";

function file(at: string): string {
  return readFileSync(path.resolve(__dirname, "../../../", at), "utf8");
}

const PHONE_LOCK_RS = "mobile/src-tauri/src/phone_lock.rs";
const shipped = (): Record<string, unknown> =>
  JSON.parse(file("mobile/src-tauri/defaults/phone-lock.json"));

beforeEach(() => {
  store.opened = [];
  store.values = shipped();
  store.saved = shipped();
  store.calls = [];
  store.unreadable = false;
  store.unsavable = false;
  vi.spyOn(console, "error").mockImplementation(() => {});
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

async function shown() {
  render(<UnlockWithSetting />);
  const group = await screen.findByRole("radiogroup", { name: "Unlock with" });
  await waitFor(() => expect(group.getAttribute("aria-busy")).toBe("false"));
  return group;
}

const radio = (name: string) => screen.getByRole("radio", { name });
const chosen = () =>
  screen
    .getAllByRole("radio")
    .filter((r) => r.getAttribute("aria-checked") === "true")
    .map((r) => r.closest("label")?.textContent);

describe("the shell and this row agree on the unlock method", () => {
  // The shell parses the stored value at launch; a spelling it does not know
  // locks the phone, and a label it does not use names a method it will not run.
  it("offers exactly the stored values and words the shell declares", () => {
    const rs = file(PHONE_LOCK_RS);
    const table = /KEYCHAIN_POLICY_VALUES: \[[^\]]*\] = \[([\s\S]*?)\];/.exec(
      rs,
    )?.[1];
    const values = [
      ...(table ?? "").matchAll(/\("([^"]+)", KeychainPolicy::(\w+)\)/g),
    ];
    const wordsFn =
      /pub fn words\(self\) -> &'static str \{([\s\S]*?)\n {4}\}/.exec(rs)?.[1];
    const words = new Map(
      [...(wordsFn ?? "").matchAll(/Self::(\w+) => "([^"]+)",/g)].map((m) => [
        m[1],
        m[2],
      ]),
    );
    expect(words.size).toBeGreaterThan(0);
    // Positive control: the parse found the table, so the comparison below
    // reads the shell's source and not an empty list.
    expect(values.length).toBeGreaterThan(0);
    expect(
      values.map(([, value, variant]) => ({
        value,
        label: words.get(variant),
      })),
    ).toEqual(UNLOCK_METHODS.map((m) => ({ ...m })));
    expect(
      /pub const KEY_KEYCHAIN_POLICY: &str = "([^"]+)"/.exec(rs)?.[1],
    ).toBe(UNLOCK_KEY);
  });
});

describe("unlock with", () => {
  it("shows both methods by name, the stored one chosen, and says when it applies", async () => {
    const group = await shown();
    expect(
      screen.getAllByRole("radio").map((r) => r.closest("label")?.textContent),
    ).toEqual(["Face ID or passcode", "Passcode only"]);
    expect(radio("Face ID or passcode").getAttribute("aria-checked")).toBe(
      "true",
    );
    expect(radio("Passcode only").getAttribute("aria-checked")).toBe("false");
    expect(group.getAttribute("aria-describedby")).toBeTruthy();
    const note = document.getElementById(
      group.getAttribute("aria-describedby") ?? "",
    );
    expect(note?.textContent).toBe(UNLOCK_NOTE);
    expect(UNLOCK_NOTE).toMatch(/next time you unlock/);
    expect(store.opened).toEqual(["hylla-mobile.json"]);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("stores Passcode only in the declaration and saves it", async () => {
    await shown();
    await act(async () => {
      fireEvent.click(radio("Passcode only"));
    });
    await waitFor(() =>
      expect(store.saved[UNLOCK_KEY]).toBe("device-passcode"),
    );
    expect(store.calls.slice(-2)).toEqual([`set ${UNLOCK_KEY}`, "save"]);
    expect(radio("Passcode only").getAttribute("aria-checked")).toBe("true");
    // Nothing else in the declaration moved.
    const { [UNLOCK_KEY]: _, ...rest } = store.saved;
    const { [UNLOCK_KEY]: __, ...before } = shipped();
    expect(rest).toEqual(before);

    await act(async () => {
      fireEvent.click(radio("Face ID or passcode"));
    });
    await waitFor(() => expect(store.saved[UNLOCK_KEY]).toBe("user-presence"));
  });

  it("is one tab stop, on the chosen method, and arrow keys change it", async () => {
    const group = await shown();
    // Tab lands on the group once, which hands focus to the chosen method.
    expect(group.tabIndex).toBe(0);
    expect(screen.getAllByRole("radio").map((r) => r.tabIndex)).toEqual([
      -1, -1,
    ]);
    await act(async () => {
      group.focus();
    });
    const first = radio("Face ID or passcode");
    expect(document.activeElement).toBe(first);
    await act(async () => {
      fireEvent.keyDown(first, { key: "ArrowDown" });
    });
    // Radix moves focus on the next task.
    await waitFor(() =>
      expect(document.activeElement).toBe(radio("Passcode only")),
    );
    await waitFor(() =>
      expect(store.saved[UNLOCK_KEY]).toBe("device-passcode"),
    );
    expect(chosen()).toEqual(["Passcode only"]);
  });

  it("a save that fails says so and shows the method still in force", async () => {
    await shown();
    store.unsavable = true;
    await act(async () => {
      fireEvent.click(radio("Passcode only"));
    });
    const alert = await screen.findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toBe("Couldn't save. Try again.");
    expect(radio("Face ID or passcode").getAttribute("aria-checked")).toBe(
      "true",
    );
    expect(store.saved[UNLOCK_KEY]).toBe("user-presence");
    // The store holds the method in force again, so a later save of anything
    // else cannot write the refused choice.
    expect(store.values[UNLOCK_KEY]).toBe("user-presence");
  });

  it("a store that cannot be read says so and chooses nothing", async () => {
    store.unreadable = true;
    await shown();
    const alert = await screen.findByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toBe("Couldn't read this setting.");
    expect(chosen()).toEqual([]);
  });

  it("a stored value the shell does not offer chooses nothing", async () => {
    store.values[UNLOCK_KEY] = "biometry-current-set";
    await shown();
    expect(chosen()).toEqual([]);
  });

  // jsdom lays nothing out, so this reads the class that sets the height; the
  // rendered size is owed to a device run.
  it("each choice is a whole row at least 44pt tall", async () => {
    await shown();
    for (const { label } of UNLOCK_METHODS) {
      const row = radio(label).closest("label");
      expect(row?.className.split(/\s+/)).toContain("min-h-11");
    }
  });
});
