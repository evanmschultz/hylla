import {
  flushBoardDrafts,
  type UnsavedDraft,
  unsavedBoardDrafts,
} from "@/features/kanban/boardDraft";
import { flushEditorDrafts } from "@/modules/editor/lib/drafts";
import { deviceDrafts } from "./fieldDraft";

function failure(id: string, what: string, error: unknown): UnsavedDraft {
  return {
    id,
    what,
    why: error instanceof Error ? error.message : String(error),
  };
}

function deviceLeft(keys: string[]): UnsavedDraft[] {
  return keys.map((key) => {
    const state = deviceDrafts().state(key);
    const why =
      state.kind === "not-kept" || state.kind === "unreadable"
        ? state.why
        : "Its latest copy is pending or could not be kept on this device.";
    return {
      id: `device/${key}`,
      what: `This device's draft (${key})`,
      why: `${why} Copy it before leaving to keep it.`,
    };
  });
}

/** A deadline cannot treat an unavailable recovery store as an empty store. */
export function unsavedDrafts(): UnsavedDraft[] {
  const board = unsavedBoardDrafts();
  try {
    return [...board, ...deviceLeft(deviceDrafts().unsuccessfulKeys())];
  } catch (error) {
    return [...board, failure("device/store", "This device's drafts", error)];
  }
}

/**
 * Every open file's unsaved text goes into its device box first, so the
 * device drain covers it. Board answers can enqueue a box's place, so the
 * device drain must come last.
 */
export async function flushDrafts(): Promise<UnsavedDraft[]> {
  const editor: UnsavedDraft[] = [];
  try {
    await flushEditorDrafts();
  } catch (error) {
    editor.push(failure("editor/save", "The editor's draft copies", error));
  }
  let board: UnsavedDraft[];
  try {
    board = await flushBoardDrafts();
  } catch (error) {
    board = [
      ...unsavedBoardDrafts(),
      failure("board/save", "The board's draft copies", error),
    ];
  }
  try {
    return [...editor, ...board, ...deviceLeft(await deviceDrafts().flush())];
  } catch (error) {
    return [
      ...editor,
      ...board,
      failure("device/store", "This device's drafts", error),
    ];
  }
}

/** A rejected save must stay visible even if a later snapshot looks empty. */
export function draftSaveFailure(
  left: UnsavedDraft[],
  error: unknown,
): UnsavedDraft[] {
  return [...left, failure("draft/save", "The drafts' save", error)];
}
