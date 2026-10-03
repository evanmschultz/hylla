/**
 * The desktop's file commands as the webview sees them, for `mockIPC`: a
 * folder tree held in memory, answered in each command's own reply shape.
 *
 * The shapes are checked against the real commands by the real-app tier
 * (`tests/real-app/explorer.test.ts`), which runs the same calls on the
 * lane's own desktop app and compares what comes back.
 */

/** One entry as `fs_read_dir` lists it (`DirEntry` in `modules/fs/tree.rs`). */
export type FakeEntry = { name: string; kind: "dir" | "file" };

/**
 * What `fs_read_dir` rejects with for a folder that is not there: the OS
 * error's own text, as `read_dir_with` passes it up.
 */
export const MISSING_FOLDER = "No such file or directory (os error 2)";

export class FakeDisk {
  /** Every `fs_copy` asked for: where dropped files were sent. */
  readonly copies: { sources: string[]; destDir: string }[] = [];
  /** Each held lease's folder, which its release names again. */
  private readonly leases = new Map<string, string>();

  /**
   * @param folders each folder's entries, by absolute path.
   * @param alias maps an asked-for path to the key it is stored under, so
   *   one tree can stand under many roots.
   */
  constructor(
    readonly folders: Record<string, FakeEntry[]>,
    private readonly alias: (path: string) => string = (p) => p,
  ) {}

  /** The `mockIPC` answer for a file command; `undefined` for any other. */
  handle(cmd: string, args: unknown): unknown {
    const a = (args ?? {}) as Record<string, unknown>;
    switch (cmd) {
      case "fs_read_dir": {
        const listing = this.folders[this.alias(String(a.path))];
        // A command's error reaches the webview as the rejected value.
        if (!listing) throw MISSING_FOLDER;
        return listing.map((e) => ({
          ...e,
          size: 1,
          mtime: 0,
          gitignored: false,
          protected: false,
        }));
      }
      case "fs_watch_add":
        return {
          outcomes: (
            a.leaseRequests as {
              requestId: string;
              leaseId: string;
              path: string;
            }[]
          ).map((r) => {
            this.leases.set(r.leaseId, r.path);
            return {
              requestId: r.requestId,
              leaseId: r.leaseId,
              status: "accepted",
              canonical: r.path,
              message: null,
            };
          }),
        };
      case "fs_watch_remove":
        return {
          outcomes: (
            (a.leaseReleases as { leaseId: string }[] | undefined) ?? []
          ).map((r) => {
            const canonical = this.leases.get(r.leaseId) ?? null;
            this.leases.delete(r.leaseId);
            return {
              requestId: null,
              leaseId: r.leaseId,
              status: "accepted",
              canonical,
              message: null,
            };
          }),
        };
      case "fs_copy":
        this.copies.push({
          sources: a.sources as string[],
          destDir: a.destDir as string,
        });
        return null;
      default:
        return undefined;
    }
  }
}
