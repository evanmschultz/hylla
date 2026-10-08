import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import type { ThemeAuthoritySnapshot } from "./customThemes";
import type { Theme } from "./types";

/** One desktop command's answer: what the Rust side returns, or throws. */
export type Answer = (args: Record<string, unknown>) => unknown;

/**
 * The desktop behind the theme provider, at the true boundary: Tauri's IPC
 * mock answers each command, so the settings store, the theme authority
 * client and the provider run for real. A command the test did not answer is
 * refused, so a provider that starts asking for something new fails loud.
 * With `events`, Tauri's own event mock carries listen, unlisten and emit;
 * without, they are commands the test answers itself.
 */
export function themeDesk(
  answers: Record<string, Answer>,
  { events = true }: { events?: boolean } = {},
): { cmd: string; args: Record<string, unknown> }[] {
  const sent: { cmd: string; args: Record<string, unknown> }[] = [];
  mockWindows("main");
  mockIPC(
    (cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      sent.push({ cmd, args });
      const answer = answers[cmd];
      if (answer === undefined)
        throw new Error(`the test's desktop has no ${cmd}`);
      return answer(args);
    },
    { shouldMockEvents: events },
  );
  return sent;
}

/** The settings store's rows, as `hylla_app_store_entries` returns them. */
export function storedPrefs(rows: Record<string, unknown>): Answer {
  return () => Object.entries(rows);
}

/** An answer that never comes, as from a desktop still busy elsewhere. */
export const never: Answer = () => new Promise(() => {});

/** A custom theme the authority can hold and select. */
export function customTheme(id: string): Theme {
  return {
    id,
    name: id,
    variants: { dark: { colors: { background: "#101010" } } },
  };
}

/**
 * A theme authority snapshot as the desktop sends it, holding a usable custom
 * theme for each of `ids` and selecting `selectedThemeId`.
 */
export function authority(
  revision: number,
  selectedThemeId = "terax-default",
  ids: string[] = [],
): ThemeAuthoritySnapshot {
  const records = ids.map(customTheme);
  return {
    schemaVersion: 1,
    revision,
    replayReceiptCapacity: 256,
    ...(revision > 1
      ? { oldestReplayRevision: Math.max(2, revision - 255) }
      : {}),
    selectedThemeId,
    // A theme is plain JSON; its type only does not say so.
    records: structuredClone(
      records,
    ) as unknown as ThemeAuthoritySnapshot["records"],
    usableRecords: structuredClone(records),
    conflicts: [],
    migrationDiagnostics: [],
  };
}
