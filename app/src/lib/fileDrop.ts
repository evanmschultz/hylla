import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { invoke } from "@tauri-apps/api/core";

/** The files a drop left, and what to tell the person about the rest. */
export type KeptDrop = { paths: string[]; problems: string[] };

/**
 * The files a drop left. On macOS the app copied, inside the drop, each file
 * macOS removes once the drag ends (a screenshot thumbnail's, a promised one
 * from Photos or Safari); with `cwd`, those copies now sit in that folder's
 * project, under `.hylla/drops/`. Anywhere else, or for a drop the app kept
 * nothing of, the paths Tauri gave are used as they are.
 */
export async function keptDrop(
  tauriPaths: string[],
  cwd: string | null,
): Promise<KeptDrop> {
  // WHY the phone never asks: its commands run on the paired computer, whose
  // catcher holds that computer's own last drop, never this phone's.
  if (isPhoneBuild()) return { paths: tauriPaths, problems: [] };
  try {
    const kept = await invoke<KeptDrop | null>("file_drop_kept", { cwd });
    return kept ?? { paths: tauriPaths, problems: [] };
  } catch (e) {
    return { paths: tauriPaths, problems: [String(e)] };
  }
}
