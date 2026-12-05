// The relay between one stock Codex TUI (`codex --remote unix://tui.sock`) and
// its private `codex app-server --listen unix://as.sock`. It forwards the TUI's
// WebSocket frames both ways unchanged and binds the thread the TUI itself
// started. For each board item addressed to the session it queues one fixed
// line on that thread with `thread/queue/add`, on a connection of its own to
// the app-server: Codex runs the line as a turn when the thread is free. The
// relay writes nothing on the TUI's connection but warnings.

import net from 'node:net';
import { randomBytes } from 'node:crypto';
import { chmodSync, rmSync } from 'node:fs';
import { createInterface } from 'node:readline';
import { addressedTo, nameSet, printable, queueLine, queueMessageId, readAckAdvice, safeId, validEvent, verified } from './board-event.mjs';

const MAX_HEAD = 64 * 1024;
// A queue/add with no reply this long may or may not have queued its line.
const QUEUE_REPLY_MS = 15000;
// How long the relay's connection may take to upgrade and initialize.
const CONNECT_MS = 10000;
// How long the relay may take, once queueing stops, to take its lines that
// have not started out of the old thread's queue.
const DRAIN_MS = 8000;
// Warnings for the TUI that arrive before it is connected.
const MAX_EARLY_WARNINGS = 20;
// The start of the relay's own request ids; a random part per launch follows.
const PRIVATE_ID = 'hylla-relay-';
// Headers the relay strips from the TUI's upgrade so the server sends plain
// text frames the relay can read.
const STRIPPED = new Set(['x-codex-app-server-compression', 'sec-websocket-extensions']);
// A refusal that says this app-server has no usable queue for the thread: the
// method is unknown, needs the experimental API, or the thread is ephemeral.
const NO_QUEUE = /unknown variant `thread\/queue\/add`|method not found|requires experimentalApi|does not support queued submissions/i;

// One whole frame: text by default; op 0x8a with the ping's payload is a pong.
export function encodeFrame(data, mask, op = 0x81) {
  const payload = Buffer.from(data);
  const len = payload.length;
  const head = len < 126 ? Buffer.from([op, len]) : len < 65536 ? Buffer.alloc(4) : Buffer.alloc(10);
  if (len >= 126 && len < 65536) { head[0] = op; head[1] = 126; head.writeUInt16BE(len, 2); }
  if (len >= 65536) { head[0] = op; head[1] = 127; head.writeBigUInt64BE(BigInt(len), 2); }
  if (!mask) return Buffer.concat([head, payload]);
  head[1] |= 0x80;
  const key = randomBytes(4);
  for (let i = 0; i < len; i++) payload[i] ^= key[i & 3];
  return Buffer.concat([head, key, payload]);
}

// Reads WebSocket frames from a byte stream; each frame keeps its raw bytes.
export class FrameReader {
  constructor(onFrame) { this.buf = Buffer.alloc(0); this.onFrame = onFrame; }
  push(chunk) {
    this.buf = this.buf.length ? Buffer.concat([this.buf, chunk]) : chunk;
    for (;;) {
      const b = this.buf;
      if (b.length < 2) return;
      let len = b[1] & 0x7f, off = 2;
      if (len === 126) { if (b.length < 4) return; len = b.readUInt16BE(2); off = 4; }
      else if (len === 127) { if (b.length < 10) return; const big = b.readBigUInt64BE(2); if (big > 1n << 31n) throw new Error('frame too large'); len = Number(big); off = 10; }
      const masked = (b[1] & 0x80) !== 0;
      const keyAt = off; if (masked) off += 4;
      if (b.length < off + len) return;
      let payload = Buffer.from(b.subarray(off, off + len));
      if (masked) for (let i = 0; i < len; i++) payload[i] ^= b[keyAt + (i & 3)];
      const frame = { fin: (b[0] & 0x80) !== 0, rsv: b[0] & 0x70, op: b[0] & 0x0f, payload, raw: Buffer.from(b.subarray(0, off + len)) };
      this.buf = b.subarray(off + len);
      this.onFrame(frame);
    }
  }
}

function readHead(sock, onHead) {
  let buf = Buffer.alloc(0);
  const onData = (chunk) => {
    buf = Buffer.concat([buf, chunk]);
    const end = buf.indexOf('\r\n\r\n');
    if (end < 0) { if (buf.length > MAX_HEAD) { sock.off('data', onData); onHead(new Error('header too long')); } return; }
    sock.off('data', onData);
    sock.pause();
    onHead(null, buf.subarray(0, end + 4).toString('latin1'), buf.subarray(end + 4));
  };
  sock.on('data', onData);
}

// canCall(tool) says whether the session's tool filters let the model call a
// board tool; the queued line and every advice name only tools it can call.
export async function startRelay({ tuiSocket, upstreamSocket, eventSocket, recipient, recipients, log = () => {}, queueReplyMs = QUEUE_REPLY_MS, connectMs = CONNECT_MS, drainMs = DRAIN_MS, canCall = () => true }) {
  const names = nameSet(recipients ?? recipient);
  if (!names) throw new Error('relay needs a recipient');
  // queued: lines the server put in the thread's queue. acked: items the model
  // acked through the board server. A queued line is not a read: only an ack says
  // the model read an item. removed: queued lines the relay took out of the
  // queue of a thread the TUI left, before they ran. mayRun: lines of such a
  // thread the relay could not take out, or whose state it does not know.
  const stats = { bound: false, threadId: null, refused: null, stopped: null, stoppedAt: null, queueRefused: null, queued: 0, queuedIds: [], acked: 0, ackedIds: [], duplicates: 0, wrongRecipient: 0, notForUs: 0, notForUsItems: [], ackable: [], failed: 0, lost: [], unknown: 0, unknownIds: [], unread: [], unreadCount: 0, removed: [], mayRun: [], rejectedConnections: 0, cards: {} };
  // The session's board name: a board batch ack names it as its author.
  const author = [...names][0];
  const noteCard = (itemId, cardId) => { if (Object.keys(stats.cards).length < 500 && typeof cardId === 'string' && cardId) stats.cards[itemId] = cardId; };
  const privateId = PRIVATE_ID + randomBytes(6).toString('hex') + '-';
  // Items that were queued, lost or may have been queued: never sent again. The
  // serve hands an item over once per session, so a lost item is not offered
  // again either: the TUI is told how to reach it.
  const handledIds = new Set();
  const pendingIds = new Set();
  const unreadIds = new Set();
  const ackedIds = new Set();
  const notForUsIds = new Set();
  // Each line the relay sent to a thread's queue, by item: its thread, its
  // queued submission id when the reply named one, and its state: queued,
  // unknown (no reply), started (the TUI saw it start, or the model acked it),
  // draining, removed or mayRun.
  const sent = new Map();
  // The tee processes that said hello on the event socket, by pid.
  const teePids = new Set();
  // Items waiting for the bound thread or for the relay's connection.
  const waiting = [];
  // The relay's own connection to the app-server, and its one queue/add on its way.
  let ctl = null, sending = null, seq = 0;
  let pendingStart, thread, refused = false, queueWarned = false, draining = null;
  // The ids of the TUI's ephemeral thread/starts that name no source: the reply
  // says whether the thread is ephemeral.
  const sideStarts = new Set();
  // Causes the TUI was already warned of.
  const warnedCauses = new Set();
  const earlyWarnings = [];
  let tui = null, upstream = null, tuiUsed = false, tuiUpgraded = false, tuiClosed = false, closed = false;
  const eventConns = new Set();
  const nextId = () => privateId + (++seq);
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const lineOf = (e) => queueLine(e.cardId, e.itemId, canCall, { kind: e.kind, author });

  // A warning the TUI draws: the app-server's own warning notification. Control
  // and bidi characters are shown as '?'. It is logged once, when it is given.
  function warnTui(message) {
    message = printable(message);
    log('warning to the TUI: ' + message);
    return drawWarning(message);
  }
  // One that comes before the TUI is connected waits for it.
  function drawWarning(message) {
    if (tuiClosed || closed) return false;
    if (!tuiUpgraded) { if (earlyWarnings.length < MAX_EARLY_WARNINGS) earlyWarnings.push(message); return false; }
    tui.write(encodeFrame(JSON.stringify({ method: 'warning', params: { message, threadId: thread ?? null } }), false));
    return true;
  }

  // A verified item that may not have reached the model, and that the relay has
  // not seen acked: the final line names it as one to ack.
  function noteAckable(e) { if (verified(e) && !ackedIds.has(e.itemId) && stats.ackable.length < 100 && !stats.ackable.includes(e.itemId)) stats.ackable.push(e.itemId); }
  const advice = (e, opts = {}) => readAckAdvice(e.cardId, e.itemId, canCall, { verified: verified(e), author, kind: e.kind, ...opts });

  // quiet: the caller names the item in the one warning of its cause.
  function lose(event, why, { quiet = false } = {}) {
    pendingIds.delete(event.itemId);
    handledIds.add(event.itemId);
    stats.failed++;
    if (stats.lost.length < 100) stats.lost.push(event.itemId);
    noteCard(event.itemId, event.cardId);
    log('item ' + event.itemId + ' not queued: ' + why);
    noteAckable(event);
    if (!quiet) warnTui('Hylla board item ' + event.itemId + ' on card ' + event.cardId + ' did not reach this terminal (' + String(why).slice(0, 200)
      + '), and the board does not send it here again. ' + advice(event));
  }
  // The items one cause lost, each with its advice, for that cause's one warning.
  const lostText = (events) => events.map((e) => ' Item ' + e.itemId + ' on card ' + e.cardId + ' did not reach this terminal, and the board does not send it here again. ' + advice(e)).join('');

  // A queue/add whose fate the relay cannot know: its line may or may not be
  // queued on thread t. It is never sent again, and the person is told to check the item.
  function unknown(event, why, t) {
    pendingIds.delete(event.itemId);
    handledIds.add(event.itemId);
    stats.unknown++;
    if (stats.unknownIds.length < 100) stats.unknownIds.push(event.itemId);
    noteCard(event.itemId, event.cardId);
    if (t) sent.set(event.itemId, { event, thread: t, submissionId: null, state: ackedIds.has(event.itemId) ? 'started' : 'unknown' });
    log('item ' + event.itemId + ' unknown: ' + why + '; its line may or may not be queued, and is not sent again');
    noteAckable(event);
    warnTui('Hylla board item ' + event.itemId + ' on card ' + event.cardId + ' may or may not have reached the model (' + String(why).slice(0, 200)
      + '); it is not sent again. ' + advice(event, { ifNotAcked: true }));
  }

  // An item the tee could not read back, or read back unconfirmed: nothing is
  // queued for it, as only a read-back says it is addressed here.
  function unread(n) {
    if (!n || typeof n.cardId !== 'string' || !n.cardId || typeof n.itemId !== 'string' || !n.itemId) { log('an unread notice with no card or item id dropped'); return; }
    const why = typeof n.reason === 'string' && n.reason ? n.reason : 'not read';
    if (handledIds.has(n.itemId) || pendingIds.has(n.itemId) || unreadIds.has(n.itemId)) { log('item ' + n.itemId + ' already here; ignored: ' + why); return; }
    unreadIds.add(n.itemId);
    stats.unreadCount++;
    if (stats.unread.length < 100) stats.unread.push(n.itemId);
    noteCard(n.itemId, n.cardId);
    log('item ' + n.itemId + ' on card ' + n.cardId + ' not read: ' + why);
    warnTui('A Hylla board notice named item ' + n.itemId + ' on card ' + n.cardId + ', but it was not read back here (' + String(why).slice(0, 200)
      + '), and the board does not send it here again. ' + readAckAdvice(n.cardId, n.itemId, canCall, { author, kind: n.kind }));
  }

  // An item this session is not a recipient of: never read or queued here. The
  // TUI gets one warning naming it and its names, as an alias missing from
  // --alias is the usual cause.
  function skipped(n) {
    const itemId = typeof n?.itemId === 'string' && n.itemId ? n.itemId : null;
    if (itemId && notForUsIds.has(itemId)) return;
    if (itemId) notForUsIds.add(itemId);
    const to = Array.isArray(n?.to) ? n.to.filter((x) => typeof x === 'string' && x).map((x) => x.slice(0, 100)).slice(0, 20) : [];
    stats.notForUs++;
    if (stats.notForUsItems.length < 100) stats.notForUsItems.push({ itemId: itemId ?? 'unknown', to });
    if (itemId) noteCard(itemId, n?.cardId);
    log('not for us: item ' + String(n?.itemId) + ' on card ' + String(n?.cardId) + ': ' + String(n?.reason ?? '').slice(0, 200));
    warnTui('Hylla board item ' + (itemId ?? 'unknown') + ' on card ' + String(n?.cardId ?? 'unknown') + ' is not for this session: it is addressed to '
      + (to.length ? to.join(',') : 'no name') + ', none of ' + [...names].join(',') + '; add --alias if one is ours.');
  }

  // The model acked an item through the board server: its line ran.
  function acked(n) {
    if (typeof n?.itemId !== 'string' || !n.itemId || ackedIds.has(n.itemId)) return;
    ackedIds.add(n.itemId);
    stats.acked++;
    noteCard(n.itemId, n.cardId);
    if (stats.ackedIds.length < 100) stats.ackedIds.push(n.itemId);
    const at = stats.ackable.indexOf(n.itemId);
    if (at >= 0) stats.ackable.splice(at, 1);
    // Its line ran: an ack that comes while the drain works on it, or after the
    // drain named it as one that may run, makes it started.
    const s = sent.get(n.itemId);
    if (s && ['queued', 'unknown', 'draining', 'mayRun'].includes(s.state)) {
      if (s.state === 'mayRun') { const i = stats.mayRun.indexOf(n.itemId); if (i >= 0) stats.mayRun.splice(i, 1); }
      s.state = 'started';
    }
    log('the model acked item ' + n.itemId);
  }

  // Queueing stops for good: the TUI left its thread, or the relay closed.
  // Items still waiting are lost. Lines already in the old thread's queue that
  // have not started are taken out of it (drain), so none runs out of sight.
  function refuse(reason, { disconnected = false } = {}) {
    if (!refused) {
      const old = thread;
      refused = true; thread = undefined; stats.bound = false; stats.stopped = reason; stats.stoppedAt = Date.now();
      if (!disconnected) stats.refused = reason;
      log('binding refused: ' + reason);
      if (!disconnected) warnTui('Hylla board items no longer reach this terminal: ' + reason + '. Start codex-board again to receive them.');
      if (old && !closed) draining = drain(old, reason).catch((e) => log('drain failed: ' + e.message));
    }
    for (const e of waiting.splice(0)) lose(e, 'queueing stopped: ' + reason);
  }

  // Takes every line the relay queued on the old thread that has not started
  // out of Codex's queue: thread/queue/list, then thread/queue/delete. The
  // lines already known to be queued go first, as Codex may start one at any
  // moment; a queue/add on its way is waited for after, and its line taken out
  // too. A line it cannot take out, or whose state it does not know, may run on
  // the old thread.
  async function drain(old, reason) {
    const until = Date.now() + drainMs;
    const left = () => Math.max(0, until - Date.now());
    const items = [];
    await takeOut(old, items, left);
    // A queue/add on its way: its outcome says whether its line is in the queue.
    if (sending) { let t; await Promise.race([sending.done, new Promise((r) => { t = setTimeout(r, left()); })]); clearTimeout(t); }
    if (sending) { const { event, conn } = sending; sending = null; unknown(event, 'its queue/add got no reply before queueing stopped', old); conn.end('its queue/add got no reply'); }
    await takeOut(old, items, left);
    finishDrain(items, reason);
  }

  // One pass of the drain over the old thread's lines still queued or unknown;
  // each is added to items.
  async function takeOut(old, items, left) {
    const mine = [...sent.values()].filter((s) => s.thread === old && (s.state === 'queued' || s.state === 'unknown'));
    if (!mine.length || closed) return;
    items.push(...mine);
    for (const s of mine) s.state = 'draining';
    const c = ctl && !ctl.gone ? ctl : openCtl();
    let ok = c.ready;
    if (!ok) { let t; ok = await Promise.race([c.readyP, new Promise((r) => { t = setTimeout(() => r(false), left()); })]); clearTimeout(t); }
    // The queue as Codex holds it: clientUserMessageId to queued submission id.
    const listed = new Map(), ids = new Set();
    let complete = false;
    if (ok && !closed) {
      let cursor = null;
      for (let page = 0; page < 50 && left() > 0; page++) {
        const r = await request(c, 'thread/queue/list', { threadId: old, cursor, limit: 100 }, left());
        if (!Array.isArray(r.result?.data)) { log('thread/queue/list failed: ' + String(JSON.stringify(r.error ?? r)).slice(0, 200)); break; }
        for (const q of r.result.data) if (q && typeof q.id === 'string') { ids.add(q.id); if (typeof q.clientUserMessageId === 'string') listed.set(q.clientUserMessageId, q.id); }
        cursor = r.result.nextCursor;
        if (typeof cursor !== 'string' || !cursor) { complete = true; break; }
      }
    }
    for (const s of mine) {
      if (closed || s.state !== 'draining' || !ok) continue;
      const id = s.submissionId && ids.has(s.submissionId) ? s.submissionId : listed.get(queueMessageId(s.event.itemId)) ?? (complete ? null : s.submissionId);
      // Not in a whole list: it left the queue, maybe after the TUI stopped watching.
      if (!id) { s.state = 'mayRun'; continue; }
      const r = await request(c, 'thread/queue/delete', { threadId: old, queuedSubmissionId: id }, left());
      if (s.state !== 'draining') continue;
      s.state = r.result?.deleted === true ? 'removed' : 'mayRun';
      log('item ' + s.event.itemId + (s.state === 'removed' ? ' removed from the Codex queue' : ' not removed from the Codex queue: ' + String(JSON.stringify(r.error ?? r.result ?? r)).slice(0, 200)));
    }
  }

  // Names the drained lines: in the stats, and in one TUI warning. A line not
  // yet judged may run on the old thread.
  function finishDrain(items, reason) {
    const removed = [], mayRun = [];
    for (const s of items) {
      if (s.state === 'draining' || s.state === 'queued' || s.state === 'unknown') s.state = 'mayRun';
      if ((s.state !== 'removed' && s.state !== 'mayRun') || s.named) continue;
      s.named = true;
      (s.state === 'removed' ? removed : mayRun).push(s.event);
      const list = s.state === 'removed' ? stats.removed : stats.mayRun;
      if (list.length < 100) list.push(s.event.itemId);
      noteCard(s.event.itemId, s.event.cardId);
      noteAckable(s.event);
    }
    const named = (events) => events.map((e) => e.itemId + ' on card ' + e.cardId).join(', ');
    let text = '';
    if (removed.length) text += '; not run, removed from the Codex queue: ' + named(removed);
    if (mayRun.length) text += '; may run on the old thread: ' + named(mayRun);
    if (!text) return;
    log('queueing stopped (' + reason + ')' + text);
    warnTui('Hylla board items queued on the thread this terminal left (' + reason + ')' + text + '.'
      + [...removed, ...mayRun].map((e) => ' ' + advice(e, { ifNotAcked: true })).join(''));
  }

  // The app-server has no queue for this thread: every item from here on is
  // lost, and the TUI and the final line say why. Nothing else is tried.
  // events: the items this refusal lost, named in its one warning.
  function queueRefused(message, events = []) {
    if (!stats.queueRefused) {
      stats.queueRefused = String(message).slice(0, 300);
      log('the Codex queue was refused: ' + stats.queueRefused);
    }
    const all = [...events, ...waiting.splice(0)];
    for (const e of all) lose(e, 'the Codex queue was refused', { quiet: !queueWarned });
    if (!queueWarned) {
      queueWarned = true;
      warnTui('Hylla board items cannot reach this terminal: Codex refused its experimental queue (' + stats.queueRefused + ').' + lostText(all));
    }
  }

  // One request on a relay connection; resolves { result }, { error },
  // { timeout } or { gone }.
  function request(c, method, params, ms) {
    return new Promise((resolve) => {
      if (!c || c.gone) return resolve({ gone: true });
      const id = nextId();
      const timer = setTimeout(() => { c.pending.delete(id); resolve({ timeout: true }); }, ms);
      c.pending.set(id, (m) => { clearTimeout(timer); resolve(m.gone ? { gone: true } : m.error ? { error: m.error } : { result: m.result }); });
      c.send({ id, method, params });
    });
  }

  // The relay's connection could not get ready: the items waiting for it are
  // lost, named in one warning for the cause.
  function ctlFailed(why) {
    const events = waiting.splice(0);
    for (const e of events) lose(e, why, { quiet: true });
    if (warnedCauses.has(why) && !events.length) return;
    warnedCauses.add(why);
    warnTui('Hylla board items cannot reach this terminal now: ' + why + '.' + lostText(events));
  }

  // The relay's own WebSocket client connection to the app-server. It
  // initializes with the experimental API, which thread/queue/add needs.
  function openCtl() {
    const c = { sock: net.connect(upstreamSocket), ready: false, gone: false, pending: new Map() };
    c.readyP = new Promise((r) => { c.onReady = r; });
    ctl = c;
    const send = (m) => { if (!c.gone) c.sock.write(encodeFrame(JSON.stringify(m), true)); };
    c.send = send;
    const end = (why) => {
      if (c.gone) return;
      c.gone = true;
      clearTimeout(stall);
      c.sock.destroy();
      if (ctl === c) ctl = null;
      log('the relay\'s connection to the app-server ended: ' + why);
      for (const cb of [...c.pending.values()]) cb({ gone: true });
      c.pending.clear();
      if (!c.ready) c.onReady(false);
      else setImmediate(pump);
    };
    // Before it is ready, the items waiting for it are lost, with this cause.
    const fail = (why) => { if (c.gone) return; const wasReady = c.ready; end(why); if (!wasReady && !closed) ctlFailed(why); };
    // A stalled app-server: no upgrade or initialize reply in time.
    const stall = setTimeout(() => { if (!c.ready) fail('the relay\'s connection to the app-server got no reply to its upgrade or initialize in ' + connectMs / 1000 + ' s'); }, connectMs);
    c.end = end;
    c.sock.on('error', (e) => fail('the relay could not connect to the app-server: ' + e.message));
    c.sock.on('close', () => fail('the relay\'s connection to the app-server closed'));
    c.sock.on('connect', () => c.sock.write('GET / HTTP/1.1\r\nHost: localhost\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: ' + randomBytes(16).toString('base64') + '\r\n\r\n'));
    readHead(c.sock, async (err, head, rest) => {
      if (err) return fail('the relay\'s connection to the app-server failed: ' + err.message);
      if (!/^HTTP\/1\.1 101 /.test(head)) return fail('the app-server refused the relay\'s connection: ' + head.split('\r\n')[0].slice(0, 100));
      let parts = [];
      const reader = new FrameReader((f) => {
        if (f.rsv) return fail('compressed frame from the app-server');
        if (f.op === 8) return fail('the app-server closed the relay\'s connection');
        // A pong carries the ping's own data.
        if (f.op === 9) { if (!c.gone) c.sock.write(encodeFrame(f.payload, true, 0x8a)); return; }
        if (f.op >= 8) return;
        parts.push(f);
        if (!f.fin) return;
        const frames = parts; parts = [];
        let msg = null;
        try { msg = JSON.parse(Buffer.concat(frames.map((x) => x.payload)).toString('utf8')); } catch {}
        if (!msg || msg.method !== undefined || msg.id === undefined) return;
        const cb = c.pending.get(msg.id);
        if (!cb) { log('late reply to ' + msg.id + ' dropped: ' + (msg.error ? 'refused' : 'answered')); return; }
        c.pending.delete(msg.id);
        cb(msg);
      });
      c.sock.on('data', (chunk) => { try { reader.push(chunk); } catch (e) { fail(e.message); } });
      if (rest.length) { try { reader.push(rest); } catch (e) { return fail(e.message); } }
      c.sock.resume();
      const r = await request(c, 'initialize', { clientInfo: { name: 'hylla-codex-board', title: null, version: '0.0.0' }, capabilities: { experimentalApi: true } }, connectMs);
      if (c.gone) return;
      if (r.error) return fail('Codex refused the relay\'s initialize (' + String(r.error.message ?? JSON.stringify(r.error)).slice(0, 200) + ')');
      if (!r.result) return fail('the relay\'s connection to the app-server got no reply to its upgrade or initialize in ' + connectMs / 1000 + ' s');
      clearTimeout(stall);
      send({ method: 'initialized' });
      c.ready = true;
      c.onReady(true);
      log('the relay\'s connection to the app-server is ready');
      pump();
    });
    return c;
  }

  // Sends the next waiting item, one at a time so the queue keeps their order.
  // A queue/add with no reply ends its connection: the next item opens a new one.
  function pump() {
    if (closed || refused || stats.queueRefused || !thread || sending || waiting.length === 0) return;
    if (!ctl) return void openCtl();
    if (!ctl.ready) return;
    const event = waiting.shift(), c = ctl, t = thread;
    const mine = { event, conn: c };
    sending = mine;
    log('queue/add for item ' + event.itemId);
    mine.done = request(c, 'thread/queue/add', { threadId: t, clientUserMessageId: queueMessageId(event.itemId), input: [{ type: 'text', text: lineOf(event), text_elements: [] }] }, queueReplyMs).then((r) => {
      if (sending !== mine) return;
      sending = null;
      if (r.timeout) {
        unknown(event, 'its queue/add got no reply in ' + queueReplyMs + ' ms', t);
        c.end('its queue/add got no reply');
      } else if (r.gone) {
        unknown(event, 'the relay\'s connection to the app-server ended while its queue/add was on its way', t);
      } else if (r.error) {
        const text = r.error.message ?? JSON.stringify(r.error);
        if (r.error.code === -32601 || NO_QUEUE.test(text)) queueRefused(text, [event]);
        else lose(event, 'Codex refused its queue/add: ' + String(text).slice(0, 200));
      } else if (typeof r.result?.queuedSubmission?.id !== 'string') {
        unknown(event, 'its queue/add reply named no queued submission', t);
      } else {
        pendingIds.delete(event.itemId);
        handledIds.add(event.itemId);
        stats.queued++;
        if (stats.queuedIds.length < 100) stats.queuedIds.push(event.itemId);
        noteCard(event.itemId, event.cardId);
        sent.set(event.itemId, { event, thread: t, submissionId: r.result.queuedSubmission.id, state: ackedIds.has(event.itemId) ? 'started' : 'queued' });
        log('item ' + event.itemId + ' queued on thread ' + t + ' as ' + r.result.queuedSubmission.id);
      }
      pump();
    });
  }

  function offer(event) {
    if (!validEvent(event)) { log('invalid event dropped'); return 'invalid'; }
    if (!addressedTo(event.to, names)) { stats.wrongRecipient++; log('event ' + event.itemId + ' for ' + event.to.join(',') + ' dropped'); return 'wrong recipient'; }
    if (handledIds.has(event.itemId) || pendingIds.has(event.itemId) || unreadIds.has(event.itemId)) { stats.duplicates++; log('duplicate ' + event.itemId + ' dropped'); return 'duplicate'; }
    if (!verified(event)) { unread({ cardId: event.cardId, itemId: event.itemId, kind: event.kind, reason: String(event.unverified) }); return 'not read back'; }
    if (!safeId(event.cardId) || !safeId(event.itemId)) { lose(event, 'its ids hold characters a queued line may not carry'); return 'unsafe id'; }
    if (refused) { lose(event, 'queueing stopped: ' + stats.stopped); return 'refused'; }
    if (stats.queueRefused) { lose(event, 'the Codex queue was refused'); return 'queue refused'; }
    pendingIds.add(event.itemId);
    waiting.push(event);
    pump();
    return 'queued';
  }

  // What the TUI sends, observed before it is forwarded: only the requests that
  // bind or leave the thread matter.
  function fromTui(msg) {
    if (msg.method === 'thread/unsubscribe') {
      if (thread && msg.params?.threadId === thread) refuse('the TUI unsubscribed from its thread');
      return;
    }
    if (!['thread/start', 'thread/resume', 'thread/fork'].includes(msg.method)) return;
    // The TUI's own side threads (a title for the thread, say) are ephemeral and
    // name a source other than the user: they neither bind nor leave the thread.
    // An ephemeral one that names no source is judged by its reply.
    const source = msg.params?.threadSource;
    if (msg.method === 'thread/start' && msg.params?.ephemeral === true) {
      if (typeof source === 'string' && source !== 'user') {
        log('the TUI started a side thread (' + source.slice(0, 50) + '); the bound thread stays');
        return;
      }
      if (source == null && msg.id != null && sideStarts.size < 100) { sideStarts.add(msg.id); return; }
    }
    if (msg.method !== 'thread/start') return refuse('the TUI sent ' + msg.method);
    if (pendingStart !== undefined || thread || msg.id == null) return refuse('the TUI started a second thread');
    pendingStart = msg.id;
  }

  // A line the relay queued on the bound thread started while the TUI watched it.
  function started(item) {
    if (item?.type !== 'userMessage') return;
    const text = Array.isArray(item.content) ? item.content.map((x) => (typeof x?.text === 'string' ? x.text : '')).join('') : '';
    for (const s of sent.values()) {
      if (s.state !== 'queued' && s.state !== 'unknown') continue;
      if (item.clientId === queueMessageId(s.event.itemId) || (text && text === lineOf(s.event))) { s.state = 'started'; log('item ' + s.event.itemId + ' started on thread ' + s.thread); }
    }
  }

  // What the server sends the TUI, observed: the reply to its thread/start
  // binds, and a queued line's user message shows that it started.
  function fromServer(msg) {
    if (msg.method === 'item/started' && thread && msg.params?.threadId === thread) return started(msg.params.item);
    if (msg.method !== undefined) return;
    if (sideStarts.has(msg.id)) {
      sideStarts.delete(msg.id);
      if (msg.error) return;
      if (msg.result?.thread?.ephemeral === true) { log('the TUI started an ephemeral thread that names no source; the bound thread stays'); return; }
      if (pendingStart !== undefined || thread || refused) return refuse('the TUI started a second thread');
      pendingStart = msg.id;
    }
    if (pendingStart === undefined || msg.id !== pendingStart) return;
    pendingStart = undefined;
    const id = msg.result?.thread?.id;
    if (msg.error || typeof id !== 'string' || !id) return refuse('the TUI thread/start failed');
    if (refused) return;
    thread = id; stats.bound = true; stats.threadId = id;
    log('bound to thread ' + id);
    pump();
  }

  function parse(payload) { try { const m = JSON.parse(payload.toString('utf8')); return m && typeof m === 'object' ? m : null; } catch { return null; } }

  function closeTui(reason) {
    if (!tui || tuiClosed) return;
    tuiClosed = true;
    log('TUI connection closed: ' + reason);
    tui.destroy(); upstream?.destroy();
    refuse('the TUI disconnected', { disconnected: true });
  }

  function onTui(sock) {
    if (closed || tuiUsed) {
      stats.rejectedConnections++;
      log('second TUI connection rejected');
      // The peer may be gone before the refusal is written: EPIPE is no crash.
      sock.on('error', () => {});
      sock.end('HTTP/1.1 409 Conflict\r\nconnection: close\r\ncontent-length: 0\r\n\r\n');
      return;
    }
    tuiUsed = true; tui = sock;
    sock.on('error', (e) => closeTui(e.message));
    sock.on('close', () => closeTui('closed'));
    readHead(sock, (err, head, rest) => {
      if (err) return closeTui(err.message);
      const [line, ...headers] = head.split('\r\n').filter(Boolean);
      if (!/^GET \S+ HTTP\/1\.1$/.test(line) || !headers.some((h) => /^upgrade:\s*websocket$/i.test(h))) {
        sock.end('HTTP/1.1 400 Bad Request\r\nconnection: close\r\ncontent-length: 0\r\n\r\n');
        return;
      }
      const kept = headers.filter((h) => !STRIPPED.has(h.split(':')[0].trim().toLowerCase()));
      const up = net.connect(upstreamSocket);
      upstream = up;
      up.on('error', (e) => closeTui('upstream ' + e.message));
      up.on('close', () => closeTui('upstream closed'));
      up.on('connect', () => up.write([line, ...kept, '', ''].join('\r\n')));
      readHead(up, (err2, upHead, upRest) => {
        if (err2) return closeTui('upstream ' + err2.message);
        sock.write(upHead);
        if (!/^HTTP\/1\.1 101 /.test(upHead)) { sock.end(upRest); return; }
        // Frames from the server, written per whole message, so a warning never
        // goes inside one.
        let parts = [];
        const fromUp = new FrameReader((f) => {
          if (f.rsv) return closeTui('compressed frame from server');
          if (f.op >= 8) { sock.write(f.raw); return; }
          parts.push(f);
          if (!f.fin) return;
          const frames = parts; parts = [];
          const msg = frames[0].op === 1 ? parse(Buffer.concat(frames.map((x) => x.payload))) : null;
          if (msg) fromServer(msg);
          for (const x of frames) sock.write(x.raw);
        });
        let tuiParts = [];
        const fromTuiFrames = new FrameReader((f) => {
          if (f.rsv) return closeTui('compressed frame from TUI');
          if (f.op < 8) {
            tuiParts.push(f);
            if (f.fin) {
              const frames = tuiParts; tuiParts = [];
              const msg = frames[0].op === 1 ? parse(Buffer.concat(frames.map((x) => x.payload))) : null;
              if (msg) fromTui(msg);
            }
          }
          up.write(f.raw);
        });
        const guard = (fn) => (chunk) => { try { fn(chunk); } catch (e) { closeTui(e.message); } };
        tuiUpgraded = true;
        for (const m of earlyWarnings.splice(0)) drawWarning(m);
        up.on('data', guard((c) => fromUp.push(c)));
        if (upRest.length) guard((c) => fromUp.push(c))(upRest);
        sock.on('data', guard((c) => fromTuiFrames.push(c)));
        if (rest.length) guard((c) => fromTuiFrames.push(c))(rest);
        up.resume(); sock.resume();
      });
    });
  }

  function onEvents(sock) {
    eventConns.add(sock);
    sock.on('error', () => {});
    sock.on('close', () => eventConns.delete(sock));
    createInterface({ input: sock, crlfDelay: Infinity }).on('line', (line) => {
      let m; try { m = JSON.parse(line); } catch { log('a line on the event socket that is not JSON dropped'); return; }
      if (m?.type === 'board_event') offer(m.event);
      else if (m?.type === 'board_unread') unread(m);
      else if (m?.type === 'board_skipped') skipped(m);
      else if (m?.type === 'board_acked') acked(m);
      else if (m?.type === 'tee_hello') { if (Number.isInteger(m.pid) && m.pid > 0 && teePids.size < 64) teePids.add(m.pid); return; }
      else return;
      // The tee keeps an item until this receipt names it.
      sock.write(JSON.stringify({ type: 'received', seq: m.seq, itemId: m.event?.itemId ?? m.itemId }) + '\n');
    });
  }

  const listen = (path, handler) => new Promise((resolve, reject) => {
    const s = net.createServer(handler);
    s.once('error', reject);
    s.listen(path, () => { chmodSync(path, 0o600); resolve(s); });
  });
  const tuiServer = await listen(tuiSocket, onTui);
  const eventServer = await listen(eventSocket, onEvents);

  return {
    stats,
    offer,
    warn: warnTui,
    // Open connections on the event socket: the tee holds one while it runs.
    eventClients: () => eventConns.size,
    // The pids of the tees that said hello: the launcher waits for their reports.
    teePids: () => [...teePids],
    // Every item the relay counted as acked this session (stats.ackedIds is capped).
    ackedIds: () => new Set(ackedIds),
    // The items whose line was queued and not taken out again that the relay
    // has not seen acked: they may have run without an ack, or not run yet.
    notAcked: () => [...sent.values()].filter((s) => (s.state === 'queued' || s.state === 'started') && !ackedIds.has(s.event.itemId) && s.submissionId).map((s) => s.event.itemId),
    // Stops queueing and waits, at most drainMs, until the lines of the left
    // thread that have not started are out of Codex's queue. The launcher calls
    // it before it stops the app-server.
    async stop(reason) {
      if (closed) return;
      refuse(reason, { disconnected: true });
      if (draining) await draining;
    },
    close() {
      if (closed) return;
      // What is still waiting is lost; a queue/add on its way is unknown.
      refuse('the relay closed', { disconnected: true });
      if (sending) { const { event } = sending; const t = stats.threadId; sending = null; unknown(event, 'the relay closed while its queue/add was on its way', t); }
      closed = true;
      // Lines the drain has not judged may run on the old thread.
      finishDrain([...sent.values()], 'the relay closed');
      ctl?.end('the relay closed');
      tui?.destroy(); upstream?.destroy();
      for (const c of eventConns) c.destroy();
      tuiServer.close(); eventServer.close();
      for (const p of [tuiSocket, eventSocket]) rmSync(p, { force: true });
    },
  };
}

