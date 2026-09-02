import { execFileSync } from "node:child_process";
import path from "node:path";

import type { FullConfig } from "@playwright/test";

/**
 * Playwright globalSetup — seeds the kanban corpus EXACTLY ONCE, before any
 * project spawns (k8 falsifier MAJOR). WHY here and not per-test: `kanban_demo`
 * mints deterministic `EventId`s (ms + per-generator counter, ZERO entropy —
 * `event.rs:221-248`) and the log's append-only PK collides if two seeders
 * writing the SAME `settings.db` mint in the same millisecond
 * (`event.rs:386-391` "ONE emitter per settings.db"). With `fullyParallel` × 3
 * viewport projects, a per-test seed would run up to 3 concurrent seeders on one
 * db — a latent CI-flake by construction. globalSetup runs in a SINGLE node
 * process before the workers fork, so the base seed can never race itself.
 *
 * Gated on `HYLLA_SETTINGS_DB`: set = this owns the single authoritative seed of
 * the live devserver's db; unset = the orch pre-seeded out-of-band and the
 * kanban live-update leg self-skips, so seeding here would be a no-op target.
 * `cwd` = workspace root (parent of `app/`) so cargo resolves the crate.
 *
 * The child's streams are CAPTURED so a failure carries what the child actually
 * said. This seeds the base corpus for EVERY project, so a discarded stderr
 * fails the whole run with no diagnostic and nothing can recover it — the bytes
 * are gone before Playwright exists, and a red here could not distinguish a
 * build error from a panic from a timeout. Captured, NEVER printed: a green run
 * stays as quiet as it was.
 */
export default function globalSetup(_config: FullConfig): void {
  const settingsDb = process.env.HYLLA_SETTINGS_DB;
  if (!settingsDb) return;
  const workspaceRoot = path.resolve(process.cwd(), "..");
  try {
    execFileSync(
      "cargo",
      ["run", "-p", "hylla-workflow", "--example", "kanban_demo", "--", settingsDb],
      { cwd: workspaceRoot, stdio: ["ignore", "pipe", "pipe"], timeout: 300_000 },
    );
  } catch (cause) {
    // Only the child's OWN streams — never the environment it ran with, which
    // carries the devserver's declaration and may carry a key.
    const failed = cause as { status?: number | null; stdout?: Buffer | null; stderr?: Buffer | null };
    const said = `${failed.stderr?.toString() ?? ""}${failed.stdout?.toString() ?? ""}`.trim();
    throw new Error(
      `kanban_demo seed failed (exit ${failed.status ?? "none"}); subprocess said:\n${said}`,
      { cause },
    );
  }
}
