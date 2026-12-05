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
 * Splits `id` at the `<artifact_id>@<branch>/` boundary.
 *
 * The rule's home is the Rust parser of a stored node id,
 * `parse_node_id` in `crates/hylla-storage-sqlite/src/reads.rs`; this mirrors
 * it. An `artifact_id` may hold `/` (`github.com/me/foo@main/…`) and `@` (a
 * local path such as `~/Drive-me@mail.com/repo`), so the text alone does not
 * say which `@` is the boundary: the first `@` with a valid artifact id before
 * it and a valid branch (up to the next `/`) after it is taken. An id with no
 * such `@` carries no artifact.
 */
export function splitHitId(id: string): SplitHitId {
  for (let at = id.indexOf("@"); at !== -1; at = id.indexOf("@", at + 1)) {
    const slash = id.indexOf("/", at + 1);
    const branch = slash === -1 ? id.slice(at + 1) : id.slice(at + 1, slash);
    if (!validArtifactField(id.slice(0, at)) || !validArtifactField(branch)) {
      continue;
    }
    if (slash === -1) return { artifact: id, path: "" };
    return {
      artifact: id.slice(0, slash),
      path: stripDotSlash(id.slice(slash + 1)),
    };
  }
  return { artifact: "", path: "" };
}

/** What `ArtifactRef::new` accepts for an artifact id or a branch. */
function validArtifactField(field: string): boolean {
  if (field === "") return false;
  for (let i = 0; i < field.length; i += 1) {
    const code = field.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) return false;
  }
  return true;
}

/** Ingest writes repo-relative paths as `./x`; the `./` carries no information. */
export function stripDotSlash(path: string): string {
  return path.startsWith("./") ? path.slice(2) : path;
}

/**
 * One id segment as the name it was written from.
 *
 * WHY: ingest escapes a declared name before it becomes a segment — `/` as
 * `%2F`, `%` as `%25` (`hylla_model::escape_name_segment`) — so `operator/`
 * stays ONE segment. This reverses exactly those two sequences and nothing
 * else, so a file path segment that happens to hold a `%` reads as written.
 */
export function decodeIdSegment(segment: string): string {
  return segment.replace(/%2F|%25/g, (seq) => (seq === "%2F" ? "/" : "%"));
}

/** Everything below the artifact, one decoded segment per entry. */
export function idSegments(id: string): string[] {
  const { path } = splitHitId(id);
  return path === "" ? [] : path.split("/").map(decodeIdSegment);
}

/**
 * The location line for one hit, split so the part that differs between two
 * otherwise identical rows (`tail`) can be kept whole while the shared head
 * gives way. Split here rather than by the caller: a decoded segment may itself
 * hold a `/` (`"pkg/sub"`), so a joined string no longer says where one ends.
 */
export interface HitWhereParts {
  head: string;
  tail: string;
}

export function hitWhere(
  id: string,
  name: string,
  hideArtifact: boolean,
): HitWhereParts {
  const segments = idSegments(id);
  if (segments.length > 1 && segments[segments.length - 1] === name) {
    segments.pop();
  }
  const artifact = hideArtifact ? "" : splitHitId(id).artifact;
  const tail = segments.pop();
  if (tail === undefined) return { head: "", tail: artifact };
  const head = [artifact, ...segments].filter((s) => s !== "").join("/");
  return { head: head === "" ? "" : `${head}/`, tail };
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
  const { head, tail } = hitWhere(id, name, hideArtifact);
  return head + tail;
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
