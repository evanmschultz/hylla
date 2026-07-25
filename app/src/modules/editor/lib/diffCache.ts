import { type GitDiffContentResult, native } from "@/modules/ai/lib/native";
import { currentWorkspaceScopeKey } from "@/modules/workspace";

const DIFF_CACHE_LIMIT = 6;
const DIFF_BASE_KEY_VERSION = "diff-base-v2";
const DIFF_CONTENT_KEY_VERSION = "diff-content-v2";
const inflight = new Map<string, Promise<GitDiffContentResult>>();
const cache = new Map<string, GitDiffContentResult>();

type DiffBaseIdentity =
  | [
      version: typeof DIFF_BASE_KEY_VERSION,
      workspaceScope: string,
      repoRoot: string,
      kind: "working",
      mode: "-" | "+",
      path: string,
    ]
  | [
      version: typeof DIFF_BASE_KEY_VERSION,
      workspaceScope: string,
      repoRoot: string,
      kind: "commit",
      sha: string,
      path: string,
    ];

function decodeBaseKey(key: string): DiffBaseIdentity | null {
  try {
    const parsed: unknown = JSON.parse(key);
    if (
      !Array.isArray(parsed) ||
      parsed.length !== 6 ||
      parsed[0] !== DIFF_BASE_KEY_VERSION ||
      typeof parsed[1] !== "string" ||
      typeof parsed[2] !== "string" ||
      typeof parsed[5] !== "string"
    ) {
      return null;
    }
    if (parsed[3] === "working" && (parsed[4] === "-" || parsed[4] === "+")) {
      return parsed as DiffBaseIdentity;
    }
    if (parsed[3] === "commit" && typeof parsed[4] === "string") {
      return parsed as DiffBaseIdentity;
    }
  } catch {
    // Cache keys are internal and versioned; malformed keys never match.
  }
  return null;
}

function sameBaseIdentity(
  left: DiffBaseIdentity,
  right: DiffBaseIdentity,
): boolean {
  return (
    left[0] === right[0] &&
    left[1] === right[1] &&
    left[2] === right[2] &&
    left[3] === right[3] &&
    left[4] === right[4] &&
    left[5] === right[5]
  );
}

function diffContentKey(baseKey: string, originalPath: string | null): string {
  const base = decodeBaseKey(baseKey);
  if (!base) throw new Error("invalid diff base key");
  return JSON.stringify([DIFF_CONTENT_KEY_VERSION, base, originalPath]);
}

function baseIdentityFromContentKey(key: string): DiffBaseIdentity | null {
  try {
    const parsed: unknown = JSON.parse(key);
    if (
      Array.isArray(parsed) &&
      parsed.length === 3 &&
      parsed[0] === DIFF_CONTENT_KEY_VERSION &&
      Array.isArray(parsed[1]) &&
      (typeof parsed[2] === "string" || parsed[2] === null)
    ) {
      return decodeBaseKey(JSON.stringify(parsed[1]));
    }
  } catch {
    // Malformed keys never match an invalidation target.
  }
  return null;
}

function touch(key: string, value: GitDiffContentResult) {
  cache.delete(key);
  cache.set(key, value);
  while (cache.size > DIFF_CACHE_LIMIT) {
    const oldest = cache.keys().next().value;
    if (oldest === undefined) break;
    cache.delete(oldest);
  }
}

export function getCachedDiff(key: string): GitDiffContentResult | undefined {
  const hit = cache.get(key);
  if (hit) {
    cache.delete(key);
    cache.set(key, hit);
  }
  return hit;
}

export function invalidateDiff(key: string): void {
  // Preserve the existing resolved-cache invalidation contract: in-flight
  // requests stay coalesced and are not cancelled or detached.
  cache.delete(key);
  const target = decodeBaseKey(key);
  if (!target) return;
  for (const contentKey of [...cache.keys()]) {
    const base = baseIdentityFromContentKey(contentKey);
    if (base && sameBaseIdentity(base, target)) cache.delete(contentKey);
  }
}

export function invalidateRepoDiffs(repoRoot: string): void {
  const workspaceScope = currentWorkspaceScopeKey();
  for (const k of [...cache.keys()]) {
    const base = baseIdentityFromContentKey(k) ?? decodeBaseKey(k);
    if (base?.[1] === workspaceScope && base[2] === repoRoot) cache.delete(k);
  }
}

export function workingDiffKey(
  repoRoot: string,
  path: string,
  mode: "-" | "+",
): string {
  return JSON.stringify([
    DIFF_BASE_KEY_VERSION,
    currentWorkspaceScopeKey(),
    repoRoot,
    "working",
    mode,
    path,
  ] satisfies DiffBaseIdentity);
}

export function commitDiffKey(
  repoRoot: string,
  sha: string,
  path: string,
): string {
  return JSON.stringify([
    DIFF_BASE_KEY_VERSION,
    currentWorkspaceScopeKey(),
    repoRoot,
    "commit",
    sha,
    path,
  ] satisfies DiffBaseIdentity);
}

export function workingDiffContentKey(
  repoRoot: string,
  path: string,
  mode: "-" | "+",
  originalPath: string | null,
): string {
  return diffContentKey(workingDiffKey(repoRoot, path, mode), originalPath);
}

export function commitDiffContentKey(
  repoRoot: string,
  sha: string,
  path: string,
  originalPath: string | null,
): string {
  return diffContentKey(commitDiffKey(repoRoot, sha, path), originalPath);
}

export async function fetchWorkingDiff(
  repoRoot: string,
  path: string,
  mode: "-" | "+",
  originalPath: string | null,
): Promise<GitDiffContentResult> {
  const key = workingDiffContentKey(repoRoot, path, mode, originalPath);
  const cached = getCachedDiff(key);
  if (cached) return cached;
  const pending = inflight.get(key);
  if (pending) return pending;
  const p = native
    .gitDiffContent(repoRoot, path, mode === "+", originalPath)
    .then((res) => {
      touch(key, res);
      return res;
    })
    .finally(() => {
      inflight.delete(key);
    });
  inflight.set(key, p);
  return p;
}

export async function fetchCommitDiff(
  repoRoot: string,
  sha: string,
  path: string,
  originalPath: string | null,
): Promise<GitDiffContentResult> {
  const key = commitDiffContentKey(repoRoot, sha, path, originalPath);
  const cached = getCachedDiff(key);
  if (cached) return cached;
  const pending = inflight.get(key);
  if (pending) return pending;
  const p = native
    .gitCommitFileDiff(repoRoot, sha, path, originalPath)
    .then((res) => {
      touch(key, res);
      return res;
    })
    .finally(() => {
      inflight.delete(key);
    });
  inflight.set(key, p);
  return p;
}
