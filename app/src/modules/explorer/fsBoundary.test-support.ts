/**
 * The desktop's file commands as the webview sees them, for `mockIPC`: a
 * folder tree held in memory, answered in each command's own reply shape.
 *
 * Every answer here, `rename` included, is checked against the real command
 * by the real-app tier (`tests/real-app/explorer.test.ts`), which makes the
 * same calls on a real desktop app and compares what comes back. The gate
 * runs that tier through `real_app_files` in `src-tauri/tests`.
 */

/**
 * One entry as `fs_read_dir` lists it (`DirEntry` in `modules/fs/tree.rs`).
 * `protected` marks a folder the desktop's declaration guards: listed, but
 * never entered by a search. A link is listed as a link, never followed;
 * `to` is what `fs_stat` finds when it is opened.
 */
export type FakeEntry =
  | { name: string; kind: "dir" | "file"; protected?: boolean }
  | { name: string; kind: "symlink"; to: "dir" | "file"; protected?: boolean };

/** The most entries one desktop search walks (`MAX_SCANNED` in `search.rs`). */
export const SEARCH_SCAN_LIMIT = 50_000;

/**
 * What `fs_read_dir` rejects with for a folder that is not there: the OS
 * error's own text, as `read_dir_with` passes it up.
 */
export const MISSING_FOLDER = "No such file or directory (os error 2)";

/**
 * Whether `rel` matches one word of a query as the desktop's matcher reads it:
 * a word marked `'` wants its letters side by side, any other wants them in
 * order; a word with a capital matches case, any other ignores it. Enough to
 * tell which way a query asked; the ranking is the desktop's.
 */
function matchesWord(rel: string, word: string): boolean {
  const exact = word.startsWith("'");
  const letters = exact ? word.slice(1) : word;
  const caseMatters = letters !== letters.toLowerCase();
  const hay = caseMatters ? rel : rel.toLowerCase();
  const needle = caseMatters ? letters : letters.toLowerCase();
  if (exact) return hay.includes(needle);
  let at = 0;
  for (const ch of needle) {
    at = hay.indexOf(ch, at);
    if (at < 0) return false;
    at += 1;
  }
  return true;
}

export class FakeDisk {
  /** Every `fs_copy` asked for: where dropped files were sent. */
  readonly copies: { sources: string[]; destDir: string }[] = [];
  /** Every `fs_search` asked for, in order: where, and the query sent. */
  readonly searches: { root: string; query: string }[] = [];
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

  /**
   * Moves one entry, and every folder below it, as `fs_rename` does: refused
   * in the desktop's own words when the source is gone or the target taken.
   * Not part of `handle`, so a spec that records renames still sees each one.
   * Its answers are the desktop's: the real-app tier makes the same moves on
   * a real disk and compares both the answers and the folders after.
   */
  rename(from: string, to: string): void {
    const split = (p: string) => {
      const at = p.lastIndexOf("/");
      return [this.alias(p.slice(0, at)), p.slice(at + 1)] as const;
    };
    const [fromDir, fromName] = split(from);
    const [toDir, toName] = split(to);
    const source = this.folders[fromDir] ?? [];
    const entry = source.find((e) => e.name === fromName);
    // A command's error reaches the webview as the rejected value.
    if (!entry) throw `not found: ${from}`;
    if ((this.folders[toDir] ?? []).some((e) => e.name === toName)) {
      throw `already exists: ${to}`;
    }
    this.folders[fromDir] = source.filter((e) => e !== entry);
    this.folders[toDir] = [
      ...(this.folders[toDir] ?? []),
      { ...entry, name: toName },
    ];
    const oldKey = this.alias(from);
    const newKey = this.alias(to);
    for (const key of Object.keys(this.folders)) {
      if (key === oldKey || key.startsWith(`${oldKey}/`)) {
        this.folders[newKey + key.slice(oldKey.length)] = this.folders[key];
        delete this.folders[key];
      }
    }
  }

  /** The `mockIPC` answer for a file command; `undefined` for any other. */
  handle(cmd: string, args: unknown): unknown {
    const a = (args ?? {}) as Record<string, unknown>;
    switch (cmd) {
      case "fs_read_dir": {
        const listing = this.folders[this.alias(String(a.path))];
        // A command's error reaches the webview as the rejected value.
        if (!listing) throw MISSING_FOLDER;
        return listing.map((e) => ({
          name: e.name,
          kind: e.kind,
          size: 1,
          mtime: 0,
          gitignored: false,
          protected: e.protected ?? false,
        }));
      }
      case "fs_stat": {
        const at = String(a.path);
        const slash = at.lastIndexOf("/");
        const entry = this.folders[this.alias(at.slice(0, slash))]?.find(
          (e) => e.name === at.slice(slash + 1),
        );
        if (!entry) throw MISSING_FOLDER;
        return {
          size: 1,
          mtime: 0,
          kind: entry.kind,
          is_dir:
            entry.kind === "symlink"
              ? entry.to === "dir"
              : entry.kind === "dir",
        };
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
      case "fs_search": {
        const root = String(a.root);
        const query = String(a.query);
        this.searches.push({ root, query });
        const words = query.split(/\s+/).filter(Boolean);
        const hits: {
          path: string;
          rel: string;
          name: string;
          is_dir: boolean;
          score: number;
        }[] = [];
        const skipped: string[] = [];
        const walk = (dir: string, rel: string) => {
          for (const e of this.folders[this.alias(dir)] ?? []) {
            const r = rel ? `${rel}/${e.name}` : e.name;
            if (e.protected) {
              skipped.push(`${root}/${r}`);
              continue;
            }
            if (words.every((w) => matchesWord(r, w))) {
              hits.push({
                path: `${root}/${r}`,
                rel: r,
                name: e.name,
                is_dir: e.kind === "dir",
                // This stand-in does not rank: every hit ties, in walk order.
                score: 0,
              });
            }
            if (e.kind === "dir") walk(`${dir}/${e.name}`, r);
          }
        };
        if (words.length > 0) walk(root, "");
        // A page of every match: `limit` from `offset`, or all from there.
        const offset = typeof a.offset === "number" ? a.offset : 0;
        const end = typeof a.limit === "number" ? offset + a.limit : undefined;
        return {
          hits: hits.slice(offset, end),
          total: hits.length,
          truncated: false,
          scan_limit: SEARCH_SCAN_LIMIT,
          skipped_protected: skipped.sort(),
        };
      }
      default:
        return undefined;
    }
  }
}
