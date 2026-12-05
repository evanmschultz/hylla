#!/usr/bin/env node
// Runs a stock Codex TUI that Hylla board events can wake.
//
//   node scripts/codex-board/launch.mjs --board-name <name> [options] [--] [codex args...]
//
// It reads the `hylla_board` MCP server entry of the person's Codex config
// with `codex mcp get hylla_board --json` and wraps it: Codex runs mcp-tee.mjs,
// and the tee runs the entry's own command. Only the entry's command and args
// change; env, cwd, timeouts, tool filters and approval keys stay as they are.
// Then it starts, in a private folder (mode 0700) under TMPDIR:
//   1. one `codex app-server --listen unix://<dir>/as.sock` with that entry;
//   2. the relay on <dir>/tui.sock (WebSocket, for the TUI) and <dir>/ev.sock
//      (board events from mcp-tee); it queues one fixed line per item on the
//      TUI's thread through its own connection to as.sock;
//   3. the stock `codex --remote unix://<dir>/tui.sock [codex args...]` in this
//      terminal.
// When the TUI exits, or this process is stopped, it stops the app-server,
// waits for the board server under it to leave the relay, closes the relay and
// removes the folder.
//
// Options:
//   --board-name <name>   the board name the serve claims and events are addressed to
//                         (required unless the serve command names --board-channel,
//                         as two words or as --board-channel=<name>)
//   --alias <name>        another name of this session (repeatable): an item
//                         addressed to it wakes the terminal too
//   --serve-json <json>   the serve command as a JSON array of strings, in place of
//                         the entry's command and args (default: the entry's; with
//                         no entry, ["hylla","serve","--board-channel",<name>])
//   --mcp-env <KEY>       the name of an environment variable the serve gets from
//                         this process's environment (repeatable; never a value;
//                         HYLLA_DATA_DIR is passed on when set)
//   --codex <path>        the codex program (default: CODEX_BIN, else the newest of
//                         "codex" on PATH and the releases of Codex's app-server daemon)
// Each option that takes a value may also be written --option=<value>.
// Codex config options after -- (-c, --config, --enable, --disable) also go to
// the app-server and to `codex mcp get`; --profile is refused, as codex
// app-server does not take it.
//   --print-entry         print the board server entry Codex would use, as
//                         `codex mcp get --json` shows it, and start nothing

import { spawn } from 'node:child_process';
import { mkdtempSync, chmodSync, rmSync, openSync, closeSync, readFileSync, readdirSync, appendFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import net from 'node:net';
import { startRelay } from './relay.mjs';
import { pickCodex, describePick, defaultCodexHome } from './codex-pick.mjs';
import { ackConfirmationUnknown, ackNotSent, finalAdvice, namedItems, printable, safeId, toolFilter } from './board-event.mjs';

const HERE = fileURLToPath(new URL('.', import.meta.url));
// The TUI does not shorten a socket path; macOS allows 103 bytes.
const MAX_SOCKET_PATH = 100;
const ENV_NAME = /^[A-Za-z_][A-Za-z0-9_]*$/;
// The MCP server name: the one Hylla's agents and the board's instructions use.
const SERVER = 'hylla_board';
// How long the board server under the app-server may take to stop.
const TEE_STOP_MS = 8000;
// How long the launcher waits, once the tee has left the relay, for its report.
const REPORT_WAIT_MS = 3000;
// How long the TUI may ignore SIGTERM before it is killed.
const TUI_KILL_MS = 3000;
// A TUI disconnect this long before the TUI exits was not its own exit.
const DISCONNECT_BEFORE_EXIT_MS = 3000;

class UsageError extends Error {}

// The last --board-channel a command names, in either spelling.
function boardChannel(cmd) {
  let served;
  for (let i = 0; i < cmd.length; i++) {
    if (cmd[i] === '--board-channel') served = cmd[i + 1];
    else if (cmd[i].startsWith('--board-channel=')) served = cmd[i].slice('--board-channel='.length);
  }
  return served;
}

// Launcher options that take a value, as two words or as --flag=value.
const VALUE_OPTIONS = new Set(['--board-name', '--alias', '--serve-json', '--codex', '--mcp-env']);
// Codex options after -- that change its config: the app-server and `codex mcp
// get` get them too, so all three read one config.
const CODEX_CONFIG = new Set(['-c', '--config', '--enable', '--disable']);
// Other codex options that take a value, skipped so a value is never read as an option.
const CODEX_VALUE = new Set(['-i', '--image', '-m', '--model', '--local-provider', '-s', '--sandbox', '-C', '--cd', '--add-dir', '-a', '--ask-for-approval', '--remote', '--remote-auth-token-env']);

// The config options in the codex arguments, as written.
function codexConfigArgs(rest) {
  const out = [];
  for (let i = 0; i < rest.length; i++) {
    const a = rest[i];
    if (a === '--') break;
    const eq = a.startsWith('--') ? a.indexOf('=') : -1;
    const flag = eq > 0 ? a.slice(0, eq) : a;
    if (flag === '-p' || flag === '--profile' || /^-p./.test(a)) {
      throw new UsageError(a + ': codex app-server does not take --profile, so the app-server and the board server under it would run without your profile; give its settings as -c options after --');
    }
    if (CODEX_CONFIG.has(flag)) {
      if (eq > 0) out.push(a);
      else if (i + 1 >= rest.length) throw new UsageError(a + ' needs a value');
      else out.push(a, rest[++i]);
    } else if (/^-c./.test(a)) out.push(a);
    else if (eq < 0 && CODEX_VALUE.has(a)) i++;
  }
  return out;
}

function parseArgs(argv) {
  const o = { aliases: [], envNames: [], rest: [] };
  for (let i = 0; i < argv.length; i++) {
    let a = argv[i], inline;
    const eq = a.indexOf('=');
    if (a.startsWith('--') && eq > 2 && VALUE_OPTIONS.has(a.slice(0, eq))) { inline = a.slice(eq + 1); a = a.slice(0, eq); }
    const value = () => {
      if (inline !== undefined) return inline;
      if (i + 1 >= argv.length) throw new UsageError(a + ' needs a value');
      return argv[++i];
    };
    const name = () => { const v = value(); if (!v) throw new UsageError(a + ' needs a non-empty name'); plainName(a, v); return v; };
    if (a === '--') { o.rest.push(...argv.slice(i + 1)); break; }
    if (a === '--board-name') o.name = name();
    else if (a === '--alias') o.aliases.push(name());
    else if (a === '--print-entry') o.printEntry = true;
    else if (a === '--serve-json') {
      const raw = value();
      try { o.serve = JSON.parse(raw); } catch (e) { throw new UsageError('--serve-json is not JSON (' + e.message + '); give the serve command as a JSON array of strings'); }
      if (!Array.isArray(o.serve) || o.serve.length === 0 || !o.serve.every((s) => typeof s === 'string' && s.length > 0)) throw new UsageError('--serve-json must be a JSON array of non-empty strings');
    }
    else if (a === '--codex') { o.codex = value(); if (!o.codex) throw new UsageError('--codex needs a path'); }
    else if (a === '--mcp-env') {
      const k = value();
      if (!ENV_NAME.test(k)) throw new UsageError('--mcp-env takes the name of a variable, never KEY=VALUE: export it in this shell and pass its name');
      o.envNames.push(k);
    }
    else if (a.startsWith('-')) throw new UsageError('unknown option ' + a + (a.startsWith('--board') || a.startsWith('--alias') ? '' : '; put codex options after --'));
    else o.rest.push(a);
  }
  o.codexCfg = codexConfigArgs(o.rest);
  if (o.serve) resolveName(o, o.serve);
  o.explicitCodex = o.codex ?? process.env.CODEX_BIN;
  if (process.env.HYLLA_DATA_DIR && !o.envNames.includes('HYLLA_DATA_DIR')) o.envNames.push('HYLLA_DATA_DIR');
  for (const k of o.envNames) if (process.env[k] === undefined) throw new UsageError('--mcp-env ' + k + ': it is not set in this environment');
  return o;
}

function privateDir() {
  for (const base of [tmpdir(), '/tmp']) {
    const dir = mkdtempSync(join(base, 'cxb-'));
    if (join(dir, 'tui.sock').length <= MAX_SOCKET_PATH) { chmodSync(dir, 0o700); return dir; }
    rmSync(dir, { recursive: true, force: true });
  }
  throw new Error('no temporary folder with a short enough path for a unix socket');
}

// A name the queued line names: one a line may carry, so none is left out of it.
function plainName(option, v) {
  if (!safeId(v)) throw new UsageError(option + ' ' + JSON.stringify(v).slice(0, 100) + ': a name starts with a letter or digit and holds only letters, digits, ".", "_", ":" and "-"');
}

// The board name: --board-name, else the --board-channel the serve command
// names. A serve that claims another name must be given as an alias.
function resolveName(o, cmd) {
  const served = boardChannel(cmd);
  o.name ??= served;
  if (!o.name) throw new UsageError('--board-name <name> is required: the board server command names no --board-channel');
  plainName('--board-name', o.name);
  if (served !== undefined && served !== o.name && !o.aliases.includes(served)) {
    throw new UsageError('the serve claims --board-channel ' + served + ' but --board-name is ' + o.name + '; give the same name, or --alias ' + served);
  }
  o.unchecked = served === undefined;
}

// `codex [cfg] mcp get hylla_board --json`: Codex's own view of the entry,
// with its config layers and the -c keys merged.
function mcpGet(cfg) {
  return new Promise((resolve) => {
    const c = preflight = spawn(o.codex, [...o.codexCfg, ...cfg, 'mcp', 'get', SERVER, '--json'], { stdio: ['ignore', 'pipe', 'pipe'] });
    let out = '', err = '';
    c.stdout.on('data', (d) => { out += d; });
    c.stderr.on('data', (d) => { err = (err + d).slice(-2000); });
    const t = setTimeout(() => c.kill('SIGKILL'), 20000);
    c.on('error', (e) => { clearTimeout(t); resolve({ fail: 'cannot run ' + o.codex + ': ' + e.message }); });
    c.on('close', (code) => {
      clearTimeout(t);
      if (code !== 0) {
        if (/No MCP server named/.test(err)) return resolve({ entry: null });
        return resolve({ fail: 'codex cannot read the board server entry (' + SERVER + '): ' + (err.trim().split('\n').slice(-3).join(' ') || 'exit ' + code) });
      }
      try { resolve({ entry: JSON.parse(out) }); } catch { resolve({ fail: 'codex mcp get printed no JSON' }); }
    });
  });
}

// The entry without the keys the launcher sets, to compare before and after.
const kept = (entry) => { const { command, args, env_vars, ...tr } = entry?.transport ?? {}; return JSON.stringify({ ...entry, transport: tr }); };
const envVarName = (v) => (typeof v === 'string' ? v : v?.name);

// Wraps the person's entry: only command and args (and env_vars, when
// --mcp-env names a variable the entry does not pass) are set. Resolves the
// -c keys and the merged entry, or { usage | fail: why }.
async function wrapEntry(evSocket) {
  const before = await mcpGet([]);
  if (before.fail) return before;
  const entry = before.entry, tr = entry?.transport;
  if (entry) {
    if (entry.enabled === false) return { usage: 'your Codex config has [mcp_servers.' + SERVER + '] with enabled = false; enable it, or run with CODEX_HOME set to another config' };
    if (tr?.type !== 'stdio' || typeof tr.command !== 'string') return { usage: 'your [mcp_servers.' + SERVER + '] entry is a ' + (tr?.type ?? 'unknown') + ' server; the launcher can only wrap a stdio command' };
  }
  let serve = o.serve;
  if (!serve && entry) serve = [tr.command, ...(tr.args ?? [])];
  try {
    if (serve) resolveName(o, serve);
    else {
      if (!o.name) throw new UsageError('--board-name <name> is required: your Codex config has no [mcp_servers.' + SERVER + '] entry to take it from');
      serve = ['hylla', 'serve', '--board-channel', o.name];
      process.stderr.write('codex-board: your Codex config has no [mcp_servers.' + SERVER + '] entry; using ' + serve.join(' ') + '\n');
    }
  } catch (e) { if (e instanceof UsageError) return { usage: e.message }; throw e; }
  if (o.unchecked) process.stderr.write('codex-board: the serve command names no --board-channel; events must be addressed to ' + [o.name, ...o.aliases].join(' or ') + '\n');
  // The entry's tool filters bind the tee's own reads too.
  const filters = [['--enabled-tools', entry?.enabled_tools], ['--disabled-tools', entry?.disabled_tools]].filter(([, v]) => Array.isArray(v)).flatMap(([f, v]) => [f, JSON.stringify(v)]);
  const teeArgs = [join(HERE, 'mcp-tee.mjs'), '--relay', evSocket, ...[o.name, ...o.aliases].flatMap((n) => ['--recipient', n]), ...filters, '--report', p.teeReport, '--', ...serve];
  const cfg = ['-c', 'mcp_servers.' + SERVER + '.command=' + JSON.stringify(process.execPath), '-c', 'mcp_servers.' + SERVER + '.args=' + JSON.stringify(teeArgs)];
  const had = tr?.env_vars ?? [];
  const add = o.envNames.filter((k) => !had.some((v) => envVarName(v) === k));
  let envVars = had;
  if (add.length) {
    if (!had.every((v) => typeof v === 'string')) return { usage: 'your [mcp_servers.' + SERVER + '] env_vars holds tables; add ' + add.join(', ') + ' to it yourself instead of --mcp-env' };
    envVars = [...had, ...add];
    // Names only: the app-server passes these variables from its own environment.
    cfg.push('-c', 'mcp_servers.' + SERVER + '.env_vars=' + JSON.stringify(envVars));
  }
  const after = await mcpGet(cfg);
  if (after.fail) return after;
  const got = after.entry, gt = got?.transport ?? {}, wrong = [];
  if (!got) wrong.push('the entry is gone');
  else {
    if (gt.command !== process.execPath) wrong.push('command');
    if (JSON.stringify(gt.args ?? []) !== JSON.stringify(teeArgs)) wrong.push('args');
    if (JSON.stringify(gt.env_vars ?? []) !== JSON.stringify(envVars)) wrong.push('env_vars');
    if (entry && kept(got) !== kept(entry)) wrong.push('other keys');
  }
  if (wrong.length) return { fail: 'codex did not merge the board server entry as expected (' + wrong.join(', ') + ')' };
  return { cfg, entry: got };
}

const canConnect = (path) => new Promise((r) => { const s = net.connect(path); s.on('connect', () => { s.destroy(); r(true); }); s.on('error', () => r(false)); });
const alive = (c) => c && c.exitCode === null && c.signalCode === null;
// Signals what is left of the app-server's process group; false when none is.
const signalGroup = (sig) => { if (!server?.pid) return false; try { process.kill(-server.pid, sig); return true; } catch { return false; } };

let o;
try { o = parseArgs(process.argv.slice(2)); }
catch (e) {
  process.stderr.write('codex-board: ' + e.message + '\n');
  process.exit(e instanceof UsageError ? 2 : 1);
}

let dir, p, logFd, relay, server, tui, preflight, serverClosed, finished = false, logEnded = false, tuiStarted = false, tuiExitAt = null, canCall = () => true;
// The log takes lines until its folder goes: what the relay says while the
// cleanup stops it is in the tail an error prints.
const log = (s) => { if (!logEnded && p) { try { appendFileSync(p.log, 'relay: ' + s + '\n'); } catch {} } };

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const cleanup = async (code) => {
  if (finished) return; finished = true;
  if (alive(tui)) {
    const gone = new Promise((r) => tui.once('exit', r));
    tui.kill('SIGTERM');
    await Promise.race([gone, new Promise((r) => setTimeout(r, 3000))]);
  }
  // Lines the relay queued that have not started come out of Codex's queue
  // while the app-server still runs, so none runs on a thread nobody watches.
  if (relay) await relay.stop('the TUI exited');
  if (alive(server)) {
    server.kill('SIGTERM');
    const t = setTimeout(() => { if (alive(server)) server.kill('SIGKILL'); }, 5000);
    await serverClosed; clearTimeout(t);
  }
  // The tee leaves the event socket only after the serve under it has closed,
  // so the board name is free once it is gone. A tee still there is asked to
  // stop through the app-server's own process group.
  let teeStuck = false;
  if (relay) {
    const waitTee = async (ms) => { const until = Date.now() + ms; while (relay.eventClients() > 0 && Date.now() < until) await sleep(50); return relay.eventClients() > 0; };
    teeStuck = await waitTee(TEE_STOP_MS);
    if (teeStuck && signalGroup('SIGTERM')) teeStuck = await waitTee(2000);
  }
  // Each tee writes its report to <teeReport>.<pid>, and its final one, at its
  // exit, ends with `tee <pid> ended`. A tee with no live link at its end
  // leaves no sign of that, so the launcher waits for the line, a while.
  const readReport = (pid) => { try { return readFileSync(p.teeReport + '.' + pid, 'utf8'); } catch { return null; } };
  // The tees that said hello, and any that wrote a report without one.
  const teePids = () => {
    const pids = new Set(relay?.teePids() ?? []);
    try { for (const n of readdirSync(dir)) { const m = /^tee-report\.(\d+)$/.exec(n); if (m) pids.add(Number(m[1])); } } catch {}
    return [...pids];
  };
  if (relay && p) {
    const until = Date.now() + REPORT_WAIT_MS;
    const ended = () => teePids().every((pid) => (readReport(pid) ?? '').endsWith('tee ' + pid + ' ended\n'));
    while (!ended() && Date.now() < until) await sleep(50);
  }
  relay?.close();
  let tail = '', unconfirmed = [], dropped = [], acksUnconfirmed = [], acksDropped = [], othersUnconfirmed = [];
  // The card of each id a report names as "<id> on card <card>".
  const reportCards = {};
  const noReport = [], provisional = [];
  try { tail = readFileSync(p.log, 'utf8').split('\n').slice(-20).join('\n'); } catch {}
  // Each tee's report names the items the relay never confirmed, the items it
  // dropped while the relay was away, and the same for acks and not-for-us
  // notices. A tee with no report, or only a provisional one, may have lost
  // more: that is said, never read as none.
  if (p) {
    for (const pid of teePids()) {
      const r = readReport(pid);
      if (r === null) { noReport.push(pid); continue; }
      if (!r.endsWith('tee ' + pid + ' ended\n')) provisional.push(pid);
      const ids = (s) => (s ? s.split(', ') : []).map((x) => { const m = /^(.*) on card (.*)$/.exec(x); if (!m) return x; reportCards[m[1]] = m[2]; return m[1]; });
      for (const m of r.matchAll(/^\d+ item\(s\) handed to the relay without its receipt: (.*)$/gm)) unconfirmed.push(...ids(m[1]));
      for (const m of r.matchAll(/^(\d+) item\(s\) dropped while the relay was away: (.*)$/gm)) dropped.push({ count: Number(m[1]), ids: ids(m[2]) });
      for (const m of r.matchAll(/^(\d+) ack\(s\) told to the relay without its receipt: (.*)$/gm)) acksUnconfirmed.push({ count: Number(m[1]), ids: ids(m[2]) });
      for (const m of r.matchAll(/^(\d+) ack\(s\) dropped while the relay was away: (.*)$/gm)) acksDropped.push({ count: Number(m[1]), ids: ids(m[2]) });
      for (const m of r.matchAll(/^(\d+) not-for-us item\(s\) (?:told to the relay without its receipt|dropped while the relay was away): (.*)$/gm)) othersUnconfirmed.push({ count: Number(m[1]), ids: ids(m[2]) });
    }
  }
  if (logFd !== undefined) { try { closeSync(logFd); } catch {} }
  logEnded = true;
  if (dir) rmSync(dir, { recursive: true, force: true });
  const s = relay?.stats;
  if (s) {
    const cards = { ...reportCards, ...s.cards };
    // A queued line is not a read: only the model's own ack says it read an item.
    let line = 'codex-board: ' + s.queued + ' board item(s) queued; ' + s.acked + ' item(s) acked by the model';
    if (s.queueRefused) line += '; the Codex queue was refused: ' + s.queueRefused;
    if (s.refused) line += '; events stopped: ' + s.refused;
    else if (s.stopped && tuiExitAt !== null && tuiExitAt - s.stoppedAt > DISCONNECT_BEFORE_EXIT_MS) {
      line += '; delivery ended: the TUI lost its connection ' + Math.round((tuiExitAt - s.stoppedAt) / 1000) + ' s before it exited, and a reconnect is refused';
    }
    if (s.failed) line += '; ' + s.failed + ' not queued (' + namedItems(s.lost, s.cards) + ')';
    if (s.unknown) line += '; ' + s.unknown + ' unknown, may or may not have reached the model (' + namedItems(s.unknownIds, s.cards) + ')';
    if (s.unreadCount) line += '; ' + s.unreadCount + ' not read here (' + namedItems(s.unread, s.cards) + ')';
    if (s.removed.length) line += '; not run, removed from the Codex queue: ' + namedItems(s.removed, s.cards);
    if (s.mayRun.length) line += '; may run on the old thread: ' + namedItems(s.mayRun, s.cards);
    // A queued line is not a read: an item the model did not ack may have run
    // without an ack, or may not have run yet.
    const notAcked = relay.notAcked();
    if (notAcked.length) line += '; queued but not acked, may have run without an ack or not run yet: ' + namedItems(notAcked, s.cards);
    if (unconfirmed.length) line += '; ' + unconfirmed.length + ' handed by the board server without the relay\'s receipt (' + namedItems(unconfirmed, cards) + ')';
    const droppedCount = dropped.reduce((n, d) => n + d.count, 0);
    if (droppedCount) line += '; ' + droppedCount + ' dropped by the board server while the relay was away (' + namedItems(dropped.flatMap((d) => d.ids), cards) + ')';
    // An ack the tee told without a receipt may or may not be in the count
    // above; one it dropped was never sent, so it is not.
    const counted = relay.ackedIds();
    line += ackConfirmationUnknown(counted, acksUnconfirmed, cards);
    line += ackNotSent(counted, acksDropped, cards);
    if (s.ackOther) line += '; ' + s.ackOther + ' ack for another item or recipient, not counted (' + namedItems(s.ackOtherIds, cards) + ')';
    if (s.ackUnreadable) line += '; ' + s.ackUnreadable + ' ack receipt(s) unreadable, not counted (' + namedItems(s.ackUnreadableIds, cards) + ')';
    if (s.rejectedLines) line += '; ' + s.rejectedLines + ' line(s) on the event socket not from the tee\'s connection, rejected';
    for (const pid of noReport) line += '; no report from board server ' + pid + ': losses unknown';
    for (const pid of provisional) line += '; only a provisional report from board server ' + pid + ': later losses unknown';
    const ackable = [...new Set([...s.ackable, ...notAcked])].filter((id) => !counted.has(id));
    if (s.failed || s.unknown || s.unreadCount || s.removed.length || s.mayRun.length || notAcked.length || unconfirmed.length || droppedCount) line += '; ' + finalAdvice(canCall, ackable, { author: o.name, cards });
    // Never read here, and never to be acked here: the names show whether an alias is missing.
    // Not counted as items to read: they are another session's.
    const othersMissed = othersUnconfirmed.reduce((n, d) => n + d.count, 0);
    if (s.notForUs || othersMissed) {
      const named = [...s.notForUsItems.map((i) => namedItems([i.itemId], cards) + ' to ' + (i.to.length ? i.to.join(',') : 'no name')), ...othersUnconfirmed.flatMap((d) => d.ids).filter((id) => !s.notForUsItems.some((i) => i.itemId === id)).map((id) => namedItems([id], cards))];
      line += '; not for this session: ' + named.join(', ') + '; add --alias if one is ours';
    }
    if (teeStuck) line += '; gave up waiting ' + TEE_STOP_MS / 1000 + ' s for the board server to stop: it may still run and hold the board name';
    // Ids and names come from the board: control and bidi characters show as '?'.
    process.stderr.write(printable(line) + '\n');
  }
  if (code && tail.trim()) process.stderr.write(tail.split('\n').map(printable).join('\n') + '\n');
  process.exit(code);
};

// Installed before anything starts, so no exit path leaves the folder or a child.
process.on('SIGINT', () => { if (!tuiStarted) cleanup(130); });
// The TUI's exit runs the cleanup; a TUI that ignores SIGTERM is killed.
let tuiKillTimer = null;
for (const sig of ['SIGTERM', 'SIGHUP']) process.on(sig, () => {
  if (!alive(tui)) return cleanup(1);
  tui.kill('SIGTERM');
  tuiKillTimer ??= setTimeout(() => { if (alive(tui)) tui.kill('SIGKILL'); }, TUI_KILL_MS);
});
process.on('uncaughtException', (e) => { process.stderr.write('codex-board: ' + (e?.message ?? e) + '\n'); cleanup(1); });
process.on('unhandledRejection', (e) => { process.stderr.write('codex-board: ' + (e?.message ?? e) + '\n'); cleanup(1); });
// The last resort, synchronous: whatever is still running is killed, the folder goes.
process.on('exit', () => {
  for (const c of [tui, server, preflight]) if (alive(c)) { try { c.kill('SIGKILL'); } catch {} }
  signalGroup('SIGKILL');
  if (dir) { try { rmSync(dir, { recursive: true, force: true }); } catch {} }
});

async function main() {
  const pick = await pickCodex({ explicit: o.explicitCodex, pathEnv: process.env.PATH, codexHome: defaultCodexHome(process.env) });
  if (finished) return;
  if (pick.error) { process.stderr.write('codex-board: ' + pick.error + '\n'); return cleanup(1); }
  process.stderr.write(describePick(pick));
  o.codex = pick.bin;
  dir = privateDir();
  p = { as: join(dir, 'as.sock'), tui: join(dir, 'tui.sock'), ev: join(dir, 'ev.sock'), log: join(dir, 'launch.log'), teeReport: join(dir, 'tee-report') };
  logFd = openSync(p.log, 'a', 0o600);
  const w = await wrapEntry(p.ev);
  if (finished) return;
  if (w.usage || w.fail) { process.stderr.write('codex-board: ' + (w.usage ?? w.fail) + '\n'); return cleanup(w.usage ? 2 : 1); }
  if (o.printEntry) { process.stdout.write(JSON.stringify(w.entry, null, 2) + '\n'); return cleanup(0); }
  const { cfg } = w;
  const names = [o.name, ...o.aliases];
  // The entry's tool filters bind the model too: advice names only tools it can call.
  canCall = toolFilter(w.entry?.enabled_tools, w.entry?.disabled_tools);
  relay = await startRelay({ tuiSocket: p.tui, upstreamSocket: p.as, eventSocket: p.ev, recipients: names, log, canCall });
  if (finished) return;
  // Its own process group: a ^C in this terminal reaches the TUI's group, never
  // the app-server or the board server under it.
  server = spawn(o.codex, ['app-server', ...o.codexCfg, '--listen', 'unix://' + p.as, ...cfg], { stdio: ['ignore', logFd, logFd], detached: true });
  serverClosed = new Promise((r) => server.on('close', r));
  server.on('error', (e) => { process.stderr.write('codex-board: cannot start codex app-server: ' + e.message + '\n'); cleanup(1); });
  const until = Date.now() + 20000;
  while (!(await canConnect(p.as))) {
    if (finished) return;
    if (!alive(server) || Date.now() > until) { process.stderr.write('codex-board: codex app-server did not start\n'); return cleanup(1); }
    await new Promise((r) => setTimeout(r, 100));
  }
  if (finished) return;
  // From here the TUI owns the terminal and reads ^C as a key.
  tuiStarted = true;
  tui = spawn(o.codex, ['--remote', 'unix://' + p.tui, ...o.rest], { stdio: 'inherit' });
  tui.on('error', (e) => { process.stderr.write('codex-board: cannot start codex: ' + e.message + '\n'); cleanup(1); });
  tui.on('exit', (code, signal) => { tuiExitAt = Date.now(); clearTimeout(tuiKillTimer); cleanup(code ?? (signal ? 1 : 0)); });
}

main().catch((e) => { process.stderr.write('codex-board: ' + e.message + '\n'); cleanup(1); });
