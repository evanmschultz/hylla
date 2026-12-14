// Picks the codex program the launcher runs. Its app-server shares the person's
// Codex state with the app-server daemon Codex keeps running, so it must never
// be older than the newest release that daemon has: an older program on state a
// newer one has written is a risk nobody has checked.

import { execFile } from 'node:child_process';
import { accessSync, constants, readdirSync, statSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';

const VERSION_TIMEOUT_MS = 10000;

// The first x.y.z[-pre] in `codex --version` output.
export function parseVersion(text) {
  const m = /(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?/.exec(String(text ?? ''));
  return m ? { text: m[0], nums: [Number(m[1]), Number(m[2]), Number(m[3])], pre: m[4] ?? null } : null;
}

// Semver order: a release is newer than a pre-release of the same numbers.
export function compareVersions(a, b) {
  for (let i = 0; i < 3; i++) if (a.nums[i] !== b.nums[i]) return a.nums[i] - b.nums[i];
  if (a.pre === b.pre) return 0;
  if (a.pre === null) return 1;
  if (b.pre === null) return -1;
  return a.pre.localeCompare(b.pre, 'en', { numeric: true });
}

const executable = (p) => { try { if (!statSync(p).isFile()) return false; accessSync(p, constants.X_OK); return true; } catch { return false; } };

// The first `codex` on PATH, as a shell finds it.
export function codexOnPath(pathEnv) {
  for (const dir of String(pathEnv ?? '').split(':')) if (dir && executable(join(dir, 'codex'))) return join(dir, 'codex');
  return null;
}

// The codex of each release the app-server daemon keeps. Only names are listed;
// no file there is read.
export function daemonReleases(codexHome) {
  const dir = join(codexHome, 'packages', 'app-server-daemon', 'releases');
  let names = [];
  try { names = readdirSync(dir).sort(); } catch { return []; }
  return names.map((n) => join(dir, n, 'codex')).filter(executable);
}

export const defaultCodexHome = (env) => env.CODEX_HOME || join(homedir(), '.codex');

function versionOf(bin) {
  return new Promise((resolve) => {
    execFile(bin, ['--version'], { timeout: VERSION_TIMEOUT_MS, encoding: 'utf8' }, (err, stdout) => {
      if (err) return resolve({ error: err.killed ? 'no answer in ' + VERSION_TIMEOUT_MS / 1000 + ' s' : String(err.message).split('\n')[0] });
      const v = parseVersion(stdout);
      resolve(v ? { version: v } : { error: 'no version in ' + JSON.stringify(String(stdout).trim().slice(0, 80)) });
    });
  });
}

// Resolves { bin, version, candidates, newestDaemon, olderThanDaemon } or { error }.
// explicit (--codex or CODEX_BIN) wins; else the newest of PATH's codex and the
// daemon's releases, PATH's on a tie. The TUI runs the same program, so it is
// never older than the server.
export async function pickCodex({ explicit, pathEnv, codexHome }) {
  const found = [];
  if (explicit) found.push({ bin: explicit, source: 'given' });
  else { const p = codexOnPath(pathEnv); if (p) found.push({ bin: p, source: 'PATH' }); }
  for (const bin of daemonReleases(codexHome)) found.push({ bin, source: 'daemon release' });
  const candidates = await Promise.all(found.map(async (c) => ({ ...c, ...(await versionOf(c.bin)) })));
  const daemon = candidates.filter((c) => c.source === 'daemon release' && c.version);
  const newestDaemon = daemon.reduce((a, c) => (!a || compareVersions(c.version, a.version) > 0 ? c : a), null);
  let pick;
  if (explicit) pick = candidates[0];
  else pick = candidates.filter((c) => c.version).reduce((a, c) => (!a || compareVersions(c.version, a.version) > 0 ? c : a), null);
  if (!pick) return { error: 'no codex program found: none on PATH answered --version, and no app-server daemon release is under ' + join(codexHome, 'packages', 'app-server-daemon', 'releases') + '; give --codex <path>', candidates };
  const olderThanDaemon = !!(newestDaemon && (!pick.version || compareVersions(pick.version, newestDaemon.version) < 0));
  return { bin: pick.bin, version: pick.version ?? null, source: pick.source, candidates, newestDaemon, olderThanDaemon };
}

// The lines the launcher prints on stderr before it starts anything.
export function describePick(p) {
  const v = (c) => (c.version ? c.version.text : 'version unknown: ' + c.error);
  const lines = ['codex-board: app-server and TUI: ' + p.bin + ' (' + (p.version ? p.version.text : 'version unknown') + ', ' + p.source + ')'];
  for (const c of p.candidates) if (c.bin !== p.bin) lines.push('codex-board:   also found: ' + c.bin + ' (' + v(c) + ', ' + c.source + ')');
  if (p.olderThanDaemon) lines.push('codex-board: warning: your Codex app-server daemon has ' + p.newestDaemon.version.text + ' (' + p.newestDaemon.bin + '), newer than the given program; both share one Codex state folder');
  return lines.join('\n') + '\n';
}
