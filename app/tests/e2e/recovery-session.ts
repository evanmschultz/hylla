import { randomUUID } from "node:crypto";
import type { BrowserContext } from "@playwright/test";

/** The devserver's recovery routes (`crates/hylla-fe-api/src/router.rs`). */
const RECOVERY_PATHS = new Set([
  "/recovery",
  "/recovery_write",
  "/recovery_delete",
]);

/**
 * Gives every request a page in `context` makes to the devserver's recovery
 * store this context's own session, so the devserver keeps its boxes in a
 * folder of their own. One devserver serves every spec running at once, and a
 * box such as `new-card` has one name on every page: without this, one spec's
 * typing would show in another's box, or be overwritten by it.
 *
 * Pages under the Tauri bridge or stub never reach these routes; both keep
 * their store in the page (`recovery-store.ts`). This covers the pages
 * that talk to the devserver over HTTP, as the board page does.
 *
 * The session is added where Playwright holds the request, after the browser
 * has judged it as the page made it, so nothing about its CORS changes.
 *
 * @returns the session name, for a spec that reads the store itself
 */
export async function isolateRecovery(
  context: BrowserContext,
): Promise<string> {
  const session = randomUUID();
  await context.route(
    (url) => RECOVERY_PATHS.has(url.pathname),
    async (route) => {
      const url = new URL(route.request().url());
      url.searchParams.set("session", session);
      await route.fallback({ url: url.toString() });
    },
  );
  return session;
}
