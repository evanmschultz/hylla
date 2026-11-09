import { readFileSync } from "node:fs";
import { join } from "node:path";

/** The board.sync declaration, in the shape `hylla_settings_board_sync_set` takes. */
export interface BoardSync {
  readonly mark_poll_ms: number;
  readonly archived_page_bytes: number;
  readonly comment_timeout_ms: number;
}

/**
 * The board.sync declaration this release ships, read from the seed file
 * `hylla-settings` compiles in. A fixture that writes or answers board.sync
 * starts from it, so a field the declaration gains reaches every fixture
 * instead of leaving one with a shape the tool refuses.
 */
export function shippedBoardSync(): BoardSync {
  const seed = join(
    import.meta.dirname,
    "../../../crates/hylla-settings/seed/board_sync.json",
  );
  return JSON.parse(readFileSync(seed, "utf8")) as BoardSync;
}
