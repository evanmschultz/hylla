#!/usr/bin/env node
// The stdio MCP server Codex starts as `hylla_board`. It runs the real Hylla
// serve as its child and passes every line both ways unchanged. Each
// `notifications/claude/channel` line, which Codex ignores, is also read back
// through the serve's own structured read and sent to the relay socket.
//
// An item it cannot read, or one whose `to` names none of its names, is sent to
// the relay as `board_unread`, so the person is told: the serve hands an item to
// a session once.
//
// Usage: node mcp-tee.mjs --relay <event socket> --recipient <name> [--recipient <alias>...]
//          [--read-timeout-ms <ms>] -- <serve command...>

import { spawn } from 'node:child_process';
import net from 'node:net';
import { CHANNEL_METHOD, decodeChannelEvent } from './board-event.mjs';

const PRIVATE_ID = 'hylla-tee-';
// A read with no reply would hold every later event behind it.
const READ_TIMEOUT_MS = 10000;
// How long the serve may outlive the end of this process's input.
const CHILD_GRACE_MS = 5000;
// Ids of reads that timed out, kept so a late reply is told apart from a stray one.
const MAX_TIMED_OUT = 64;

function parseArgs(argv) {
  const out = { cmd: [], names: [], readTimeoutMs: READ_TIMEOUT_MS };
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--') { out.cmd = argv.slice(i + 1); break; }
    if (argv[i] === '--relay') out.relay = argv[++i];
    else if (argv[i] === '--recipient') out.names.push(argv[++i]);
    else if (argv[i] === '--read-timeout-ms') out.readTimeoutMs = Number(argv[++i]);
    else throw new Error('unknown argument ' + argv[i]);
  }
  if (!out.relay || out.names.length === 0 || !out.names.every(Boolean) || out.cmd.length === 0 || !(out.readTimeoutMs > 0)) {
    throw new Error('usage: mcp-tee.mjs --relay <socket> --recipient <name> [--recipient <alias>...] [--read-timeout-ms <ms>] -- <serve command...>');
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

function relayLink(path) {
  let sock = null, backlog = [], stopped = false, timer = null;
  const connect = () => {
    if (stopped) return;
    const s = net.connect(path);
    s.on('connect', () => { sock = s; for (const l of backlog) s.write(l); backlog = []; });
    s.on('error', () => {});
    s.on('close', () => { if (sock === s) sock = null; if (!stopped) { timer = setTimeout(connect, 500); timer.unref(); } });
  };
  connect();
  return {
    send(obj) { const l = JSON.stringify(obj) + '\n'; if (sock) sock.write(l); else if (backlog.length < 1000) backlog.push(l); else warn('relay unreachable; dropped ' + (obj.event?.itemId ?? obj.itemId ?? 'an event')); },
    // Resolves once what was written is out, or after a short cap.
    stop() {
      stopped = true; clearTimeout(timer);
      if (!sock) return Promise.resolve();
      const s = sock;
      return new Promise((r) => { const t = setTimeout(r, 1000); s.end(() => { clearTimeout(t); r(); }); });
    },
  };
}

function main() {
  const args = parseArgs(process.argv.slice(2));
  const child = spawn(args.cmd[0], args.cmd.slice(1), { stdio: ['pipe', 'pipe', 'inherit'] });
  const relay = relayLink(args.relay);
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
        timedOut.add(id);
        if (timedOut.size > MAX_TIMED_OUT) timedOut.delete(timedOut.values().next().value);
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
      if (typeof itemId === 'string' && itemId && typeof cardId === 'string' && cardId) relay.send({ type: 'board_unread', cardId, itemId, reason });
    };
    const run = async () => {
      if (!ready) await new Promise((r) => waiting.push(r));
      const { event, drop } = await decodeChannelEvent(note, args.names, call);
      if (event) return relay.send({ type: 'board_event', event });
      warn('dropped ' + (itemId ?? '') + ': ' + drop);
      unread(drop);
    };
    chain = chain.then(run).catch((e) => { warn('read of ' + (itemId ?? 'an item') + ' failed: ' + e.message); unread('read failed: ' + e.message); });
  }

  const flushIn = lines(process.stdin, (bytes) => {
    const msg = parse(bytes);
    if (!childGone) child.stdin.write(bytes);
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
    // A reply to the tee's own read never reaches Codex, whether it is awaited, late or stray.
    if (msg && msg.method === undefined && typeof msg.id === 'string' && msg.id.startsWith(PRIVATE_ID)) {
      const cb = pending.get(msg.id);
      if (cb) { pending.delete(msg.id); cb(msg); }
      else if (timedOut.delete(msg.id)) warn('late reply to ' + msg.id + ' dropped');
      else warn('reply to unknown ' + msg.id + ' dropped');
      return;
    }
    process.stdout.write(bytes);
    if (msg?.method === CHANNEL_METHOD) onChannel(msg);
  });
  child.stdout.on('end', flushOut);
  child.stdin.on('error', () => {});
  process.stdout.on('error', () => child.kill('SIGTERM'));

  for (const sig of ['SIGTERM', 'SIGINT', 'SIGHUP']) process.on(sig, () => child.kill('SIGTERM'));
  child.on('error', (e) => { warn('cannot start the serve: ' + e.message); childGone = true; relay.stop(); process.exit(127); });
  child.on('exit', () => { childGone = true; });
  // 'close' comes after the serve's stdout has ended, so its last lines, a
  // reply to a pending read among them, are out: only then do reads fail.
  child.on('close', (code, signal) => {
    clearTimeout(graceTimer);
    childGone = true;
    for (const [id, cb] of pending) { pending.delete(id); cb({ error: { message: 'the serve exited' } }); }
    process.exitCode = code ?? (signal ? 1 : 0);
    // Let the reads failed just above tell the relay, then flush every pipe before exiting.
    const settled = Promise.race([chain, new Promise((r) => setTimeout(r, 1000))]);
    settled.then(() => relay.stop()).then(() => process.stderr.write('', () => process.stdout.write('', () => process.exit())));
  });
}

main();
