/**
 * Turns a search hit's `NodeId` into the two things a person needs to tell one
 * hit from another: WHERE it lives, and WHICH part of it the query matched.
 *
 * WHY here and not on the wire: `hylla_model::SearchHit` carries no path, but a
 * `NodeId` IS the path (`<artifact_id>@<branch>/<file>/<decl-chain>`,
 * `hylla_model::ids`), so the discriminator is already in hand and a backend
 * round trip would only re-send it.
 *
 * WHY the artifact key is conditional: it is identical on every row of a
 * scope-pinned search, and a column that never varies cannot distinguish
 * anything — it is noise competing with the segment that can (RULE ZERO).
 */

/** A hit id split at the `<artifact_id>@<branch>/` boundary. */
export interface SplitHitId {
  /** `<artifact_id>@<branch>`, or `""` when the id carries no such prefix. */
  artifact: string;
  /** Everything below the artifact, `./` stripped; `""` for an artifact root. */
  path: string;
}

/**
 * Splits `id` at the first `/` following the first `@`.
 *
 * An `artifact_id` may itself contain `/` (`github.com/me/foo@main/…`), so the
 * `@` is the only anchor the boundary can be found from; a leading-segment
 * split would cut inside the artifact.
 */
export function splitHitId(id: string): SplitHitId {
  const at = id.indexOf("@");
  const slash = at === -1 ? -1 : id.indexOf("/", at + 1);
  if (slash === -1) {
    return { artifact: at === -1 ? "" : id, path: "" };
  }
  return {
    artifact: id.slice(0, slash),
    path: stripDotSlash(id.slice(slash + 1)),
  };
}

/** Ingest writes repo-relative paths as `./x`; the `./` carries no information. */
function stripDotSlash(path: string): string {
  return path.startsWith("./") ? path.slice(2) : path;
}

/**
 * The artifact key every id shares, or `null` when they differ (or there are
 * none) — the test for whether that key can distinguish anything on screen.
 */
export function sharedArtifact(ids: readonly string[]): string | null {
  if (ids.length === 0) return null;
  const first = splitHitId(ids[0]).artifact;
  if (first === "") return null;
  return ids.every((id) => splitHitId(id).artifact === first) ? first : null;
}

/**
 * The location line for one hit.
 *
 * The trailing segment is dropped when it merely repeats `name`: that segment
 * is what the row's first line already says, and repeating it pushes the
 * segment that DOES differ out of view.
 *
 * `hideArtifact` is the caller's answer to [`sharedArtifact`].
 */
export function hitLocation(
  id: string,
  name: string,
  hideArtifact: boolean,
): string {
  const { artifact, path } = splitHitId(id);
  const segments = path === "" ? [] : path.split("/");
  if (segments.length > 1 && segments[segments.length - 1] === name) {
    segments.pop();
  }
  const below = segments.join("/");
  if (hideArtifact) return below;
  return below === "" ? artifact : `${artifact}/${below}`;
}

/** One run of a marked string: consecutive characters that all matched, or all did not. */
export interface MarkRun {
  text: string;
  matched: boolean;
}

/**
 * Splits `text` into alternating matched/unmatched runs on a case-insensitive
 * LITERAL `query`.
 *
 * Literal, never a regex: real queries carry `.`, `::`, `(` and `*`, and a
 * regex would let `.` mark every character — a highlight that claims a match
 * the search never made.
 *
 * An empty/whitespace query, or one absent from `text`, yields a single
 * unmatched run: absence of a mark asserts nothing, which is the honest answer
 * when the backend matched on something other than the display name.
 *
 * A query covering the WHOLE text is left unmarked too. A mark earns its ink by
 * separating the matched part from the rest, and a mark over every character of
 * every row separates nothing — it is the row-wide highlight a reader has to
 * look past to reach the line that does distinguish (RULE ZERO).
 */
export function markRuns(text: string, query: string): MarkRun[] {
  const needle = query.trim().toLowerCase();
  if (needle === "" || text === "") return [{ text, matched: false }];
  const hay = text.toLowerCase();
  const runs: MarkRun[] = [];
  let cursor = 0;
  for (;;) {
    const found = hay.indexOf(needle, cursor);
    if (found === -1) break;
    if (found > cursor) {
      runs.push({ text: text.slice(cursor, found), matched: false });
    }
    runs.push({
      text: text.slice(found, found + needle.length),
      matched: true,
    });
    cursor = found + needle.length;
  }
  if (runs.length === 0) return [{ text, matched: false }];
  if (runs.length === 1 && cursor === text.length) {
    return [{ text, matched: false }];
  }
  if (cursor < text.length) {
    runs.push({ text: text.slice(cursor), matched: false });
  }
  return runs;
}
