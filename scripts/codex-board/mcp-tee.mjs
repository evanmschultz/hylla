#!/usr/bin/env node
// The stdio MCP server Codex starts as `hylla_board`. It runs the real Hylla
// serve as its child and passes every line both ways unchanged. Each
// `notifications/claude/channel` line, which Codex ignores, is also read back
// through the serve's own structured read and sent to the relay socket.
//
// An item it cannot read is sent to the relay as `board_unread`, so the person
// is told: the serve hands an item to a session once. An item whose `to`, or
// whose read-back `to`, names none of its names is not for this session: it is
// only logged (`board_skipped`), never reported as one to read.
//
// A read the session's tool filters (--enabled-tools, --disabled-tools: JSON
// arrays, as the Codex entry has them) forbid is never made; the event then
// carries only what the notification says, marked unverified.
//
// The tee keeps each item it hands to the relay, and each ack and not-for-us
// notice, until the relay sends a `received` line for it, sends it again after
// a reconnect, and names those still without one on its last stderr lines. A `hylla_card_ack` that
// passes through it and succeeds, or an ack item of a `hylla_card_ack_batch` or
// `hylla_board_batch` call, is told to the relay as `board_acked`, with the
// receipt the serve's reply names: its receipt id, card id, item id and
// recipient, which is the session that acked; null when the tee cannot read a
// whole receipt from it.
//
// Usage: node mcp-tee.mjs --relay <event socket> --recipient <name> [--recipient <alias>...]
//          [--read-timeout-ms <ms>] [--enabled-tools <json>] [--disabled-tools <json>]
//          [--report <file>] [--max-kept <n>] -- <serve command...>
// --report names a path prefix: the tee writes its report to <prefix>.<pid>, and
// writes it whole again each time, so the last write is the report. It names
// the items, acks and not-for-us notices without a receipt and what was dropped
// while the relay was away, each as `<item id> on card <card id>` when its card is known, and ends with `tee <pid> provisional` (on a signal,
// and before it leaves the relay socket) or `tee <pid> ended` (at its exit, the
// only final report). The app-server does not pass a board server's stderr on,
// and the launcher reads the file. --max-kept lowers
// the number of items kept for a relay that is away (for tests).

import { spawn } from 'node:child_process';
import net from 'node:net';
import { renameSync, writeFileSync } from 'node:fs';
import { randomBytes } from 'node:crypto';
import { CHANNEL_METHOD, decodeChannelEvent, toolFilter } from './board-event.mjs';

// The tee's own request ids: a random part per run, so no id Codex sends is
// taken for one; a reply is swallowed only when its id is one the tee sent.
const PRIVATE_ID = 'hylla-tee-' + randomBytes(6).toString('hex') + '-';
// How long the tee waits at its end for the relay's receipts.
const RECEIPT_WAIT_MS = 1000;
// Items kept for a relay that is away; more are dropped, and the report names them.
const MAX_KEPT = 1000;
// Item ids the report names per list.
const MAX_REPORT_IDS = 100;
// A read with no reply would hold every later event behind it.
const READ_TIMEOUT_MS = 10000;
// How long the serve may outlive the end of this process's input.
const CHILD_GRACE_MS = 5000;

function parseArgs(argv) {
  const out = { cmd: [], names: [], readTimeoutMs: READ_TIMEOUT_MS, enabled: null, disabled: null, maxKept: MAX_KEPT };
  const list = (flag, raw) => {
    let v; try { v = JSON.parse(raw); } catch { throw new Error(flag + ' takes a JSON array of tool names'); }
    if (v !== null && !(Array.isArray(v) && v.every((s) => typeof s === 'string'))) throw new Error(flag + ' takes a JSON array of tool names');
    return v;
  };
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--') { out.cmd = argv.slice(i + 1); break; }
    if (argv[i] === '--relay') out.relay = argv[++i];
    else if (argv[i] === '--recipient') out.names.push(argv[++i]);
    else if (argv[i] === '--read-timeout-ms') out.readTimeoutMs = Number(argv[++i]);
    else if (argv[i] === '--enabled-tools') out.enabled = list(argv[i], argv[++i]);
    else if (argv[i] === '--disabled-tools') out.disabled = list(argv[i], argv[++i]);
    else if (argv[i] === '--report') out.report = argv[++i];
    else if (argv[i] === '--max-kept') out.maxKept = Number(argv[++i]);
    else throw new Error('unknown argument ' + argv[i]);
  }
  if (!out.relay || out.names.length === 0 || !out.names.every(Boolean) || out.cmd.length === 0 || !(out.readTimeoutMs > 0) || !(Number.isInteger(out.maxKept) && out.maxKept > 0)) {
    throw new Error('usage: mcp-tee.mjs --relay <socket> --recipient <name> [--recipient <alias>...] [--read-timeout-ms <ms>] [--enabled-tools <json>] [--disabled-tools <json>] [--report <file>] [--max-kept <n>] -- <serve command...>');
  }
  return out;
}

// Calls back once per whole line, newline included, with the exact bytes.
function lines(stream, onLine) {
  let buf = Buffer.alloc(0);
  stream.on('data', (chunk) => {
    buf = buf.length ? Buffer.concat([buf, chunk]) : chunk;
    let at;
    while ((at = buf.indexOf(0x0a)) >= 0) { onLine(buf.subarray(0, at + 1)); buf = buf.subarray(at + 1); }
  });
  return () => { if (buf.length) onLine(buf); buf = Buffer.alloc(0); };
}

function parse(bytes) { try { return JSON.parse(bytes.toString('utf8')); } catch { return null; } }

const warn = (s) => process.stderr.write('hylla mcp-tee: ' + s + '\n');

// The link to the relay. Each line sent with a receipt is kept until the
// relay's `received` line names its seq, and is written again on each new
// connection. Each connection starts with a `tee_hello` line naming this
// process, so the launcher knows whose report to wait for.
// The kinds of kept lines, as the report names them.
const KINDS = { board_event: 'item', board_unread: 'item', board_acked: 'ack', board_skipped: 'skipped' };
function relayLink(path, maxKept) {
  let sock = null, backlog = [], stopped = false, timer = null, seq = 0, onSettled = null;
  const kept = new Map();
  // Lines dropped because `kept` was full, by kind: their count and the first ids.
  const dropped = { item: { count: 0, ids: [] }, ack: { count: 0, ids: [] }, skipped: { count: 0, ids: [] } };
  const connect = () => {
    if (stopped) return;
    const s = net.connect(path);
    s.on('connect', () => {
      sock = s;
      s.write(JSON.stringify({ type: 'tee_hello', pid: process.pid }) + '\n');
      for (const k of kept.values()) s.write(k.line);
      for (const l of backlog) s.write(l);
      backlog = [];
    });
    lines(s, (bytes) => {
      const m = parse(bytes);
      if (m?.type === 'received' && kept.delete(m.seq) && kept.size === 0) onSettled?.();
    });
    s.on('error', () => {});
    s.on('close', () => { if (sock === s) sock = null; if (!stopped) { timer = setTimeout(connect, 500); timer.unref(); } });
  };
  connect();
  return {
    dropped,
    // The kept lines still without a receipt, by kind: their ids.
    unresolved: () => {
      const out = { item: [], ack: [], skipped: [] };
      for (const k of kept.values()) out[k.kind].push(k.named);
      return out;
    },
    send(obj, receipt = false) {
      const what = obj.event?.itemId ?? obj.itemId ?? 'an event';
      // The report names an item with its card, when the line names one.
      const cardId = obj.event?.cardId ?? obj.cardId;
      const named = typeof cardId === 'string' && cardId ? what + ' on card ' + cardId : what;
      if (receipt) {
        const kind = KINDS[obj.type] ?? 'item';
        if (kept.size >= maxKept) {
          dropped[kind].count++;
          if (dropped[kind].ids.length < MAX_REPORT_IDS) dropped[kind].ids.push(named);
          return warn('relay unreachable; dropped ' + what);
        }
        obj = { ...obj, seq: ++seq };
        const line = JSON.stringify(obj) + '\n';
        // Kept after the link ended too: the report at exit names it.
        kept.set(obj.seq, { line, itemId: what, named, kind });
        if (sock && !stopped) sock.write(line);
        return;
      }
      const l = JSON.stringify(obj) + '\n';
      if (sock && !stopped) sock.write(l); else if (backlog.length < maxKept) backlog.push(l); else warn('relay unreachable; dropped ' + what);
    },
    // Waits a short while for the receipts still owed, calls beforeEnd, then
    // ends the link.
    async stop(beforeEnd) {
      if (kept.size && sock) await new Promise((r) => { const t = setTimeout(r, RECEIPT_WAIT_MS); onSettled = () => { clearTimeout(t); r(); }; });
      stopped = true; clearTimeout(timer);
      beforeEnd();
      if (sock) { const s = sock; await new Promise((r) => { const t = setTimeout(r, 1000); s.end(() => { clearTimeout(t); r(); }); }); }
    },
  };
}

// The items an ack call acks: hylla_card_ack's one, each of
// hylla_card_ack_batch's items, and each `ack` item of hylla_board_batch with
// its place in the batch.
function ackItems(name, a) {
  const one = (i, index) => (typeof i?.item_id === 'string' && i.item_id ? [{ itemId: i.item_id, cardId: i.card_key, index }] : []);
  if (name === 'hylla_card_ack') return one(a);
  if (name === 'hylla_card_ack_batch' && Array.isArray(a?.items)) return a.items.flatMap((i) => one(i));
  if (name === 'hylla_board_batch' && Array.isArray(a?.items)) return a.items.flatMap((i, index) => (i?.op === 'ack' ? one(i, index) : []));
  return [];
}

// A tool result's structured value: structuredContent, or its text as JSON.
function structured(result) {
  if (result?.structuredContent && typeof result.structuredContent === 'object') return result.structuredContent;
  try { return JSON.parse(result?.content?.find?.((c) => c.type === 'text')?.text); } catch { return undefined; }
}

// What the serve's receipt says was acked, and who acked it: the recipient is
// the acking session, the serve's own channel author. The serve itself refuses
// an ack for an item not addressed to the session. Every ack route's receipt
// (hylla_card_ack's reply, each hylla_card_ack_batch item, a landed
// hylla_board_batch ack item's result) names the same four fields: receipt id,
// card id, item id and recipient. A receipt missing any of them gives null, as
// does a reply the tee cannot read: the relay counts that ack as one whose
// receipt is unreadable. The relay counts an ack only when a whole receipt
// matches an item it handled and one of the session's names.
const filled = (v) => typeof v === 'string' && v.length > 0;
const receiptOf = (r) => (r && typeof r === 'object' && !Array.isArray(r)
  && filled(r.receipt_id) && filled(r.card_id) && filled(r.item_id) && filled(r.recipient)
  ? { receiptId: r.receipt_id, cardId: r.card_id, itemId: r.item_id, recipient: r.recipient } : null);

// The acks a successful reply landed, each with the receipt the reply names.
// hylla_card_ack's reply is its receipt. A batch counts an item only when the
// reply names that item's own outcome: a board batch item whose status is
// `landed` (its result is the receipt), or the hylla_card_ack_batch item
// naming its item id (the item is the receipt). A reply that names no outcomes
// confirms nothing. receiptOf judges each receipt the same way.
function landed(name, acked, result) {
  const value = structured(result);
  if (name === 'hylla_card_ack') return acked.map((a) => ({ ...a, receipt: receiptOf(value) }));
  const outcomes = value?.items;
  if (!Array.isArray(outcomes)) return [];
  if (name === 'hylla_board_batch') {
    return acked.flatMap((a) => { const o = outcomes.find((x) => x?.index === a.index && x?.status === 'landed'); return o ? [{ ...a, receipt: receiptOf(o.result) }] : []; });
  }
  return acked.flatMap((a) => { const o = outcomes.find((x) => x?.item_id === a.itemId); return o ? [{ ...a, receipt: receiptOf(o) }] : []; });
}

function main() {
  const args = parseArgs(process.argv.slice(2));
  const child = spawn(args.cmd[0], args.cmd.slice(1), { stdio: ['pipe', 'pipe', 'inherit'] });
  const relay = relayLink(args.relay, args.maxKept);
  const canCall = toolFilter(args.enabled, args.disabled);
  // Codex's ack calls on their way, by request id: the items they ack and a
  // timer that forgets a call with no reply.
  const ackCalls = new Map();
  let lastReport = null, lastWarned = '', ended = false;
  // The report, written whole each time. A signal or the end of the link
  // writes it as provisional, since a tee stopped by a signal may not get to
  // its end; the exit writes the final one, with whatever came after.
  function report(final) {
    if (ended) return;
    if (final) ended = true;
    const u = relay.unresolved(), d = relay.dropped, lines = [];
    if (u.item.length) lines.push(u.item.length + ' item(s) handed to the relay without its receipt: ' + u.item.join(', '));
    if (d.item.count) lines.push(d.item.count + ' item(s) dropped while the relay was away: ' + d.item.ids.join(', '));
    if (u.ack.length) lines.push(u.ack.length + ' ack(s) told to the relay without its receipt: ' + u.ack.join(', '));
    if (d.ack.count) lines.push(d.ack.count + ' ack(s) dropped while the relay was away: ' + d.ack.ids.join(', '));
    if (u.skipped.length) lines.push(u.skipped.length + ' not-for-us item(s) told to the relay without its receipt: ' + u.skipped.join(', '));
    if (d.skipped.count) lines.push(d.skipped.count + ' not-for-us item(s) dropped while the relay was away: ' + d.skipped.ids.join(', '));
    const text = [...lines, 'tee ' + process.pid + (final ? ' ended' : ' provisional')].join('\n') + '\n';
    if (text === lastReport) return;
    lastReport = text;
    if (lines.join('\n') !== lastWarned) { lastWarned = lines.join('\n'); for (const l of lines) warn(l); }
    if (!args.report) return;
    const file = args.report + '.' + process.pid;
    try { writeFileSync(file + '.tmp', text, { mode: 0o600 }); renameSync(file + '.tmp', file); } catch (e) { warn('cannot write ' + file + ': ' + e.message); }
  }
  process.on('exit', () => report(true));
  const pending = new Map();
  const timedOut = new Set();
  let seq = 0, ready = false, childGone = false, graceTimer = null;
  const waiting = [];

  function call(name, args2) {
    return new Promise((resolve, reject) => {
      if (childGone) return reject(new Error('the serve has exited'));
      const id = PRIVATE_ID + (++seq);
      const timer = setTimeout(() => {
        pending.delete(id);
        // Kept until its reply comes or the serve ends: one id per timeout in
        // the serve's life, so no late reply of it ever reaches Codex.
        timedOut.add(id);
        reject(new Error(name + ' got no reply in ' + args.readTimeoutMs + ' ms'));
      }, args.readTimeoutMs);
      pending.set(id, (msg) => {
        clearTimeout(timer);
        if (msg.error) return reject(new Error(JSON.stringify(msg.error)));
        const r = msg.result;
        if (r?.isError) return reject(new Error(JSON.stringify(r.content)));
        if (r?.structuredContent) return resolve(r.structuredContent);
        const t = r?.content?.find?.((c) => c.type === 'text')?.text;
        try { resolve(JSON.parse(t)); } catch { reject(new Error('tool result is not JSON')); }
      });
      child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method: 'tools/call', params: { name, arguments: args2 } }) + '\n');
    });
  }

  // Events are decoded one at a time, in the order the serve sent them.
  let chain = Promise.resolve();
  function onChannel(note) {
    const itemId = note.params?.meta?.item_id, cardId = note.params?.meta?.card_id;
    const unread = (reason) => {
      const kind = note.params?.meta?.kind;
      if (typeof itemId === 'string' && itemId && typeof cardId === 'string' && cardId) relay.send({ type: 'board_unread', cardId, itemId, ...(typeof kind === 'string' && kind ? { kind } : {}), reason }, true);
    };
    const run = async () => {
      if (!ready) await new Promise((r) => waiting.push(r));
      const { event, drop, notForUs, to } = await decodeChannelEvent(note, args.names, call, { canCall });
      if (event) {
        if (event.unverified) warn(event.itemId + ' not read back: ' + event.unverified);
        return relay.send({ type: 'board_event', event }, true);
      }
      if (notForUs) {
        warn('not for us: ' + (itemId ?? '') + ': ' + drop);
        if (typeof itemId === 'string' && typeof cardId === 'string') relay.send({ type: 'board_skipped', cardId, itemId, to: to ?? [], reason: drop }, true);
        return;
      }
      warn('dropped ' + (itemId ?? '') + ': ' + drop);
      unread(drop);
    };
    chain = chain.then(run).catch((e) => { warn('read of ' + (itemId ?? 'an item') + ' failed: ' + e.message); unread('read failed: ' + e.message); });
  }

  const flushIn = lines(process.stdin, (bytes) => {
    const msg = parse(bytes);
    if (!childGone) child.stdin.write(bytes);
    if (msg?.method === 'tools/call' && msg.id != null) {
      const acked = ackItems(msg.params?.name, msg.params?.arguments);
      if (acked.length) {
        const key = JSON.stringify(msg.id);
        clearTimeout(ackCalls.get(key)?.timer);
        const timer = setTimeout(() => ackCalls.delete(key), args.readTimeoutMs);
        timer.unref();
        ackCalls.set(key, { name: msg.params?.name, acked, timer });
      }
    }
    if (msg?.method === 'notifications/initialized' && !ready) { ready = true; for (const r of waiting.splice(0)) r(); }
  });
  process.stdin.on('end', () => {
    flushIn();
    child.stdin.end();
    // A serve that keeps running after its input ends would hold the board name.
    graceTimer = setTimeout(() => { warn('the serve outlived its input by ' + CHILD_GRACE_MS + ' ms; stopping it'); child.kill('SIGTERM'); setTimeout(() => child.kill('SIGKILL'), 2000).unref(); }, CHILD_GRACE_MS);
  });

  const flushOut = lines(child.stdout, (bytes) => {
    const msg = parse(bytes);
    // A reply to the tee's own read never reaches Codex, whether it is awaited
    // or late. Every other reply does, whatever its id looks like.
    if (msg && msg.method === undefined && typeof msg.id === 'string') {
      const cb = pending.get(msg.id);
      if (cb) { pending.delete(msg.id); cb(msg); return; }
      if (timedOut.delete(msg.id)) { warn('late reply to ' + msg.id + ' dropped'); return; }
    }
    if (msg && msg.method === undefined && msg.id != null) {
      const key = JSON.stringify(msg.id), call = ackCalls.get(key);
      if (call) {
        ackCalls.delete(key);
        clearTimeout(call.timer);
        if (!msg.error && !msg.result?.isError) for (const a of landed(call.name, call.acked, msg.result)) relay.send({ type: 'board_acked', itemId: a.itemId, cardId: a.cardId, receipt: a.receipt }, true);
      }
    }
    process.stdout.write(bytes);
    if (msg?.method === CHANNEL_METHOD) onChannel(msg);
  });
  child.stdout.on('end', flushOut);
  child.stdin.on('error', () => {});
  process.stdout.on('error', () => child.kill('SIGTERM'));

  for (const sig of ['SIGTERM', 'SIGINT', 'SIGHUP']) process.on(sig, () => { report(false); child.kill('SIGTERM'); });
  child.on('error', (e) => { warn('cannot start the serve: ' + e.message); childGone = true; relay.stop(() => report(false)).then(() => process.exit(127)); });
  child.on('exit', () => { childGone = true; });
  // 'close' comes after the serve's stdout has ended, so its last lines, a
  // reply to a pending read among them, are out: only then do reads fail.
  child.on('close', (code, signal) => {
    clearTimeout(graceTimer);
    childGone = true;
    for (const [id, cb] of pending) { pending.delete(id); cb({ error: { message: 'the serve exited' } }); }
    // No reply comes from a serve that has exited.
    timedOut.clear();
    process.exitCode = code ?? (signal ? 1 : 0);
    // Let the reads failed just above tell the relay, then flush every pipe before exiting.
    const settled = Promise.race([chain, new Promise((r) => setTimeout(r, 1000))]);
    settled.then(() => relay.stop(() => report(false))).then(() => {
      process.stderr.write('', () => process.stdout.write('', () => process.exit()));
    });
  });
}

main();
