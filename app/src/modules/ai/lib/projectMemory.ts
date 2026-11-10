import { native } from "./native";

/** Workspace-root file the agent reads as project memory and `/init` writes. */
export const PROJECT_MEMORY_FILE = "HYLLA.md";

// Counts UTF-16 units, not bytes, and a failed read is cached as absent; fix before AI chat is enabled; card a35-project-memory-before-chat-2026-11-07.
const PROJECT_MEMORY_MAX_BYTES = 32 * 1024;
type MemoryCacheEntry = { content: string | null; mtime: number };
const projectMemoryCache = new Map<string, MemoryCacheEntry>();

export async function readProjectMemory(
  workspaceRoot: string | null,
): Promise<string | null> {
  if (!workspaceRoot) return null;
  const path = `${workspaceRoot.replace(/\/$/, "")}/${PROJECT_MEMORY_FILE}`;
  const cached = projectMemoryCache.get(workspaceRoot);
  if (cached && Date.now() - cached.mtime < 30_000) return cached.content;
  try {
    const r = await native.readFile(path);
    if (r.kind !== "text") {
      projectMemoryCache.set(workspaceRoot, {
        content: null,
        mtime: Date.now(),
      });
      return null;
    }
    const content =
      r.content.length > PROJECT_MEMORY_MAX_BYTES
        ? r.content.slice(0, PROJECT_MEMORY_MAX_BYTES)
        : r.content;
    projectMemoryCache.set(workspaceRoot, { content, mtime: Date.now() });
    return content;
  } catch {
    projectMemoryCache.set(workspaceRoot, { content: null, mtime: Date.now() });
    return null;
  }
}
