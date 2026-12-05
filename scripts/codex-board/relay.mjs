// The relay between one stock Codex TUI (`codex --remote unix://tui.sock`) and
// its private `codex app-server --listen unix://as.sock`. It forwards the
// WebSocket frames both ways unchanged, binds the thread the TUI itself
// started, and starts one turn on that thread for each board event addressed
// to the recipient, on the TUI's own upstream connection. The turn's
// notifications reach the TUI as its own; the relay swallows only the replies
// to its own requests, matched by exact id.

import net from 'node:net';
import { createHash, randomBytes } from 'node:crypto';
import { chmodSync, rmSync } from 'node:fs';
import { createInterface } from 'node:readline';
import { addressedTo, eventToolOutput, lossToolOutput, nameSet, readAckAdvice, validEvent } from './board-event.mjs';

const MAX_HEAD = 64 * 1024;
const MAX_ATTEMPTS = 3;
// The first pause after a refusal; each later one doubles.
const RETRY_BASE_MS = 1000;
// A thread that looks busy but sends nothing for this long may have lost its
// end notification: the relay asks the server for its status.
const STALE_BUSY_MS = 60000;
// How long a turn/start or a thread/read of the relay's own may go unanswered.
const INJECT_REPLY_MS = 15000;
// After a TUI request whose turn may live on another thread, how long the relay
// waits for that turn's turn/started before it treats the thread as idle.
const AWAIT_START_MS = 2000;
// Turns that tell the model of lost items, per session; each names up to MAX_NOTICE_ITEMS.
const MAX_LOSS_NOTICES = 3;
const MAX_NOTICE_ITEMS = 20;
// Warnings for the TUI that arrive before it is connected.
const MAX_EARLY_WARNINGS = 20;
// Requests by which the TUI starts work on its thread.
const TURN_STARTERS = new Set(['turn/start', 'review/start', 'thread/compact/start']);
// The start of the relay's own request ids; a random part per launch follows.
const PRIVATE_ID = 'hylla-relay-';
// Headers the relay strips from the TUI's upgrade so the server sends plain
// text frames the relay can read.
const STRIPPED = new Set(['x-codex-app-server-compression', 'sec-websocket-extensions']);

export function encodeFrame(text, mask) {
  const payload = Buffer.from(text, 'utf8');
  const len = payload.length;
  const head = len < 126 ? Buffer.from([0x81, len]) : len < 65536 ? Buffer.alloc(4) : Buffer.alloc(10);
  if (len >= 126 && len < 65536) { head[0] = 0x81; head[1] = 126; head.writeUInt16BE(len, 2); }
  if (len >= 65536) { head[0] = 0x81; head[1] = 127; head.writeBigUInt64BE(BigInt(len), 2); }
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
// board tool; the advice the relay gives names only tools it can call.
export async function startRelay({ tuiSocket, upstreamSocket, eventSocket, recipient, recipients, log = () => {}, retryBaseMs = RETRY_BASE_MS, staleBusyMs = STALE_BUSY_MS, injectReplyMs = INJECT_REPLY_MS, lossNotices = true, canCall = () => true }) {
  const names = nameSet(recipients ?? recipient);
  if (!names) throw new Error('relay needs a recipient');
  // accepted: turn/starts the server answered with a turn. turnsStarted: those
  // whose turn then started on the bound thread. acked: items the model acked
  // through the board server. None of them says the model read an item.
  const stats = { bound: false, threadId: null, refused: null, stopped: null, stoppedAt: null, injected: 0, accepted: 0, turnsStarted: 0, acked: 0, ackedIds: [], duplicates: 0, wrongRecipient: 0, notForUs: 0, notForUsItems: [], invalid: 0, failed: 0, lost: [], unknown: 0, unknownIds: [], unread: [], unreadCount: 0, rejectedConnections: 0, tuiConnected: false, notices: 0 };
  // The relay's own request ids: a random part per launch and a counter.
  const privateId = PRIVATE_ID + randomBytes(6).toString('hex') + '-';
  // Items a turn/start was accepted for, or whose turn/start may have run: the
  // relay never sends them again. The serve hands an item over once per
  // session, so an item that failed here is not offered again either: the TUI
  // is told to read it by hand.
  const handledIds = new Set();
  const pendingIds = new Set();
  const unreadIds = new Set();
  const ackedIds = new Set();
  const notForUsIds = new Set();
  // The tee processes that said hello on the event socket, by pid.
  const teePids = new Set();
  const queue = [];
  const activeTurns = new Set();
  const completedTurns = new Set();
  // Turns seen starting on the bound thread, for a reply that comes after its turn/started.
  const startedTurns = new Set();
  // Accepted turn/starts whose turn has not yet started on the bound thread, by turn id.
  const validating = new Map();
  // Turns running on another thread, by turn id: their thread.
  const foreignTurns = new Map();
  // TUI requests that start work on the bound thread, by id: their method.
  const tuiTurnRequests = new Map();
  // TUI requests that start work on another thread, by id: { threadId, method }.
  // Each holds delivery until its reply, and its turn then until it ends.
  const foreignRequests = new Map();
  // Activity per thread: a counter value taken at the last request, reply or
  // notification about it. A status read counts only when nothing about its
  // thread came after the read was sent.
  let tick = 0;
  const epoch = new Map();
  const touch = (threadId) => { if (typeof threadId === 'string' && threadId) epoch.set(threadId, ++tick); };
  // Turns a TUI request started that may run on another thread, by turn id: a timer.
  const awaitingStart = new Map();
  // The relay's thread/read requests, by id: { threadId, timer }.
  const probes = new Map();
  // Ids of the relay's requests that got no reply in time, so a late reply is
  // swallowed. None is let go before its reply comes: the set lives as long as
  // the one TUI connection, and grows by one per timeout on it.
  const abandoned = new Set();
  let pendingStart, thread, refused = false, statusActive = false;
  // After a turn/start that got no reply in time, the bound thread counts as
  // busy until the server shows it idle: that turn may still run.
  let awaitIdle = false;
  // A thread other than the bound one that the TUI's last thread-scoped request
  // named, when the TUI last named one, and whether the TUI was told items wait.
  let elsewhere = null, elsewhereAt = 0, elsewhereTick = 0, elsewhereWarned = false;
  // Threads whose systemError or notLoaded status the TUI was told of.
  const errorWarned = new Set();
  let inject = null, seq = 0, retryTimer = null, retryAt = 0, staleTimer = null, lastActivity = 0;
  let notice = null, noticesQueued = 0;
  const earlyWarnings = [];
  let tui = null, upstream = null, upstreamReady = false, tuiMidMessage = false, tuiUsed = false, tuiUpgraded = false, closed = false;
  const eventConns = new Set();
  const nextId = () => privateId + (++seq);
  const forget = (id) => { abandoned.add(id); };

  // A warning the TUI draws: the app-server's own `warning` notification.
  function warnTui(message) {
    log('warning to the TUI: ' + message);
    if (tuiClosed || closed) return false;
    if (!tuiUpgraded) { if (earlyWarnings.length < MAX_EARLY_WARNINGS) earlyWarnings.push(message); return false; }
    tui.write(encodeFrame(JSON.stringify({ method: 'warning', params: { message, threadId: thread ?? null } }), false));
    return true;
  }

  // The serve does not hand this item to this session again, so the person is
  // told how to reach it.
  function warnUnread(cardId, itemId, why) {
    warnTui('Hylla board item ' + itemId + ' on card ' + cardId + ' did not reach this terminal (' + String(why).slice(0, 200)
      + '), and the board does not send it here again. ' + readAckAdvice(cardId, itemId, canCall));
  }

  // The footer warning is easy to miss, so a loss is also told to the model in
  // one turn of its own; several losses share a turn still queued, and the
  // count of such turns is capped. A notice that fails makes no new notice.
  function noticeLoss(cardId, itemId, why) {
    if (!lossNotices || refused || closed) return;
    if (notice && queue.includes(notice)) {
      if (notice.items.length < MAX_NOTICE_ITEMS) notice.items.push({ cardId, itemId, why: String(why).slice(0, 200) });
      return;
    }
    if (noticesQueued >= MAX_LOSS_NOTICES) { log('no more loss notices this session; ' + itemId + ' is only in the warnings'); return; }
    noticesQueued++;
    notice = { notice: true, items: [{ cardId, itemId, why: String(why).slice(0, 200) }], attempts: 0, busyRetries: 0 };
    queue.push(notice);
    setImmediate(drain);
  }

  function lose(event, why) {
    pendingIds.delete(event.itemId);
    // The serve does not offer it again: a resend of it is only a duplicate.
    handledIds.add(event.itemId);
    stats.failed++;
    if (stats.lost.length < 100) stats.lost.push(event.itemId);
    log('item ' + event.itemId + ' not delivered: ' + why);
    warnUnread(event.cardId, event.itemId, why);
    noticeLoss(event.cardId, event.itemId, why);
  }

  // An entry taken off the queue for good: an event is lost, a notice is dropped.
  function drop(entry, why) {
    if (entry.notice) log('loss notice for ' + entry.items.map((i) => i.itemId).join(', ') + ' not delivered: ' + why);
    else lose(entry.event, why);
  }

  // A turn/start whose fate the relay cannot know: it may or may not have run.
  // It is never sent again, and the person is told to check the item.
  function unknown(entry, why) {
    if (entry.notice) { log('loss notice for ' + entry.items.map((i) => i.itemId).join(', ') + ': unknown whether it ran: ' + why); return; }
    const e = entry.event;
    pendingIds.delete(e.itemId);
    handledIds.add(e.itemId);
    stats.unknown++;
    if (stats.unknownIds.length < 100) stats.unknownIds.push(e.itemId);
    log('item ' + e.itemId + ' unknown: ' + why + '; it may or may not have reached the model, and is not sent again');
    warnTui('Hylla board item ' + e.itemId + ' on card ' + e.cardId + ' may or may not have reached the model (' + String(why).slice(0, 200)
      + '); it is not sent again. ' + readAckAdvice(e.cardId, e.itemId, canCall, { ifNotAcked: true }));
  }

  // A turn/start the server took, once its turn started on the bound thread.
  function turnStarted(entry, turnId) {
    if (entry.notice) stats.notices++;
    else stats.turnsStarted++;
    log('turn ' + turnId + ' started for ' + label(entry));
  }

  // An item the tee could not read back: it never reached the relay's queue.
  function unread(n) {
    if (!n || typeof n.cardId !== 'string' || !n.cardId || typeof n.itemId !== 'string' || !n.itemId) { stats.invalid++; return; }
    const why = typeof n.reason === 'string' && n.reason ? n.reason : 'not read';
    if (handledIds.has(n.itemId) || pendingIds.has(n.itemId) || unreadIds.has(n.itemId)) { log('item ' + n.itemId + ' already here; ignored: ' + why); return; }
    unreadIds.add(n.itemId);
    stats.unreadCount++;
    if (stats.unread.length < 100) stats.unread.push(n.itemId);
    log('item ' + n.itemId + ' on card ' + n.cardId + ' not read: ' + why);
    warnUnread(n.cardId, n.itemId, why);
    noticeLoss(n.cardId, n.itemId, why);
  }

  // An item this session is not a recipient of: never read here, and neither
  // the TUI nor the model is asked to ack it. The TUI gets one warning naming
  // it and its names, as an alias missing from --alias is the usual cause.
  function skipped(n) {
    const itemId = typeof n?.itemId === 'string' && n.itemId ? n.itemId : null;
    if (itemId && notForUsIds.has(itemId)) return;
    if (itemId) notForUsIds.add(itemId);
    const to = Array.isArray(n?.to) ? n.to.filter((x) => typeof x === 'string' && x).map((x) => x.slice(0, 100)).slice(0, 20) : [];
    stats.notForUs++;
    if (stats.notForUsItems.length < 100) stats.notForUsItems.push({ itemId: itemId ?? 'unknown', to });
    log('not for us: item ' + String(n?.itemId) + ' on card ' + String(n?.cardId) + ': ' + String(n?.reason ?? '').slice(0, 200));
    warnTui('Hylla board item ' + (itemId ?? 'unknown') + ' on card ' + String(n?.cardId ?? 'unknown') + ' is not for this session: it is addressed to '
      + (to.length ? to.join(',') : 'no name') + ', none of ' + [...names].join(',') + '; add --alias if one is ours.');
  }

  // The model acked an item through the board server.
  function acked(n) {
    if (typeof n?.itemId !== 'string' || !n.itemId || ackedIds.has(n.itemId)) return;
    ackedIds.add(n.itemId);
    stats.acked++;
    if (stats.ackedIds.length < 100) stats.ackedIds.push(n.itemId);
    log('the model acked item ' + n.itemId);
  }

  // The first call stops delivery. A later one with the connection gone still
  // counts what was on its way, so a refusal before it never hides that item.
  function refuse(reason, { disconnected = false } = {}) {
    if (!refused) {
      refused = true; thread = undefined; stats.bound = false; stats.stopped = reason; stats.stoppedAt = Date.now();
      if (!disconnected) stats.refused = reason;
      log('binding refused: ' + reason);
      if (!disconnected) warnTui('Hylla board events no longer reach this terminal: ' + reason + '. Start codex-board again to receive them.');
      clearTimeout(retryTimer); clearTimeout(staleTimer); staleTimer = null;
    }
    // With the connection gone, a turn/start on its way gets no reply, and an
    // accepted turn never shows its start: whether they ran is unknown.
    // Without a disconnect, a reply may still come.
    if (disconnected) {
      if (inject) { const entry = inject.entry; clearTimeout(inject.timer); inject = null; unknown(entry, reason + ' while its turn/start was on its way'); }
      for (const [turnId, entry] of validating) { validating.delete(turnId); unknown(entry, reason + ' before its turn ' + turnId + ' was seen to start'); }
      for (const p of probes.values()) clearTimeout(p.timer);
      probes.clear();
    }
    for (const entry of queue.splice(0)) drop(entry, reason);
  }

  // Work in flight that a reply or a short timer ends.
  const inFlight = () => !!inject || tuiTurnRequests.size > 0 || foreignRequests.size > 0 || awaitingStart.size > 0 || probes.size > 0;
  // A turn the bound thread reports, which only its end, or the thread's own idle, ends.
  const threadBusy = () => activeTurns.size > 0 || statusActive || awaitIdle;
  // Work the TUI sees on another thread.
  const foreignBusy = () => foreignTurns.size > 0;
  const busy = () => inFlight() || threadBusy() || foreignBusy() || elsewhere !== null;
  const markActive = (id) => { if (typeof id === 'string' && !completedTurns.has(id)) activeTurns.add(id); };
  const markCompleted = (id) => {
    activeTurns.delete(id);
    completedTurns.add(id);
    // Only a late turn/started for a recent turn needs this; keep it small.
    if (completedTurns.size > 64) completedTurns.delete(completedTurns.values().next().value);
  };
  // The bound thread is idle by the server's word: no tracked turn runs on it
  // now. A later turn/started still marks its turn active: only turn/completed
  // says a turn is over.
  const clearBound = () => { activeTurns.clear(); statusActive = false; awaitIdle = false; };
  const clearElsewhere = () => { elsewhere = null; elsewhereWarned = false; setImmediate(drain); };
  // A turn a TUI request started on another thread, or one seen there.
  const trackForeign = (turnId, threadId) => {
    if (typeof turnId !== 'string' || !turnId || completedTurns.has(turnId)) return;
    if (threadId === thread) markActive(turnId);
    else foreignTurns.set(turnId, threadId);
  };
  const clearForeign = (threadId) => { for (const [id, t] of foreignTurns) if (t === threadId) foreignTurns.delete(id); };

  const label = (entry) => entry.notice ? 'the loss notice for ' + entry.items.map((i) => i.itemId).join(', ') : 'item ' + entry.event.itemId;

  // The backoff after a refusal while the thread was idle.
  function retryLater(ms) {
    retryAt = Date.now() + ms;
    clearTimeout(retryTimer); retryTimer = setTimeout(() => drain(), ms);
  }

  // While a thread looks busy, a timer checks that it still sends something.
  // Silence is not idle: after staleBusyMs of it, the relay asks the server for
  // the status of each busy thread (thread/read), and clears what the server
  // reports idle. A thread the server reports active, or does not answer for,
  // gets no turn/start; the next ask waits another staleBusyMs.
  // The same holds while the TUI names another thread: once it has named none
  // for staleBusyMs and the server says the bound thread is idle, delivery goes on.
  const quietSince = () => Math.max(lastActivity, elsewhere !== null ? elsewhereAt : 0);
  function armStale() {
    if (staleTimer || closed || refused) return;
    staleTimer = setTimeout(() => {
      staleTimer = null;
      if (closed || refused || queue.length === 0) return;
      if (!threadBusy() && !foreignBusy() && elsewhere === null) return drain();
      const quiet = Date.now() - quietSince();
      // A probe never goes inside a TUI message: its frames would split it.
      if (inFlight() || tuiMidMessage || quiet < staleBusyMs) return armStale();
      probe(quiet);
    }, Math.max(50, quietSince() + staleBusyMs - Date.now()));
  }

  function probe(quiet) {
    if (tuiMidMessage || !upstreamReady) return armStale();
    const threads = new Set(foreignTurns.values());
    if (threadBusy() || elsewhere !== null) threads.add(thread);
    // The thread the TUI works on is read too: the bound thread's idle alone
    // says nothing about the work the TUI started there.
    if (elsewhere !== null) threads.add(elsewhere);
    log((elsewhere !== null ? 'the TUI named no other thread' : 'a busy thread sent nothing') + ' for ' + Math.round(quiet / 1000) + ' s; asking the server for the status of ' + [...threads].join(', '));
    const sentAt = Date.now();
    lastActivity = sentAt;
    const round = { sentTick: ++tick, idle: new Set() };
    for (const threadId of threads) {
      const id = nextId();
      probes.set(id, { threadId, round, timer: setTimeout(() => onProbe(id, null), injectReplyMs) });
      upstream.write(encodeFrame(JSON.stringify({ id, method: 'thread/read', params: { threadId } }), true));
    }
  }

  function onProbe(id, msg) {
    const p = probes.get(id);
    if (!p) return;
    probes.delete(id);
    clearTimeout(p.timer);
    if (!msg) forget(id);
    const bound = p.threadId === thread;
    let type = msg?.result?.thread?.status?.type;
    // The stock server answers a read of a thread it has not loaded with this error.
    if (!bound && !type && /^thread not (loaded|found)\b/.test(String(msg?.error?.message ?? ''))) type = 'notLoaded';
    // A read sent before the latest activity on its thread is a stale snapshot.
    const fresh = (epoch.get(p.threadId) ?? 0) < p.round.sentTick;
    // A thread the server has not loaded runs no turn, but it takes none
    // either: the stock server refuses a turn/start on it (thread not found).
    // So only another thread may read notLoaded and be clear.
    const clear = type === 'idle' || (type === 'notLoaded' && !bound);
    if (clear && fresh) {
      log('the server says thread ' + p.threadId + ' is ' + type + '; its tracked turns are cleared');
      p.round.idle.add(p.threadId);
      if (bound) clearBound();
      else clearForeign(p.threadId);
    } else if (clear) {
      log('the server says thread ' + p.threadId + ' is ' + type + ', but the thread was active after the read went out; nothing is cleared');
    } else {
      log('the server says thread ' + p.threadId + ' is ' + (type ?? (msg ? 'unreadable: ' + JSON.stringify(msg.error ?? null) : 'silent: no reply in ' + injectReplyMs + ' ms')) + '; no turn/start is tried');
      if ((type === 'systemError' || (type === 'notLoaded' && bound)) && !errorWarned.has(p.threadId)) {
        errorWarned.add(p.threadId);
        warnTui('Hylla board items wait: the app-server says thread ' + p.threadId + ' is ' + (type === 'systemError' ? 'in systemError' : 'not loaded, so it takes no turn') + ', so no board turn starts while it looks busy.');
      }
    }
    if (probes.size === 0) {
      // The TUI named no other thread since the reads went out, and both the
      // bound thread and the one it worked on read idle: it is back.
      if (elsewhere !== null && elsewhereTick < p.round.sentTick && p.round.idle.has(thread) && p.round.idle.has(elsewhere)) {
        log('the TUI named no other thread for ' + staleBusyMs + ' ms, and threads ' + thread + ' and ' + elsewhere + ' read idle; delivery goes on');
        clearElsewhere();
      }
      lastActivity = Date.now(); setImmediate(drain);
    }
  }

  function drain() {
    if (closed || refused || !thread || !upstreamReady || tuiMidMessage || inFlight() || queue.length === 0) return;
    // The TUI is on another thread: delivery waits until a request of its names
    // the bound one, or until it is quiet and the bound thread reads idle.
    if (elsewhere !== null) {
      if (!elsewhereWarned) {
        elsewhereWarned = true;
        warnTui('Hylla board items wait while this terminal works on thread ' + elsewhere + '; they go once it is back on thread ' + thread
          + ', or once it names no other thread for ' + Math.round(staleBusyMs / 1000) + ' s and the server says thread ' + thread + ' is idle.');
      }
      return armStale();
    }
    if (threadBusy() || foreignBusy()) return armStale();
    const wait = retryAt - Date.now();
    if (wait > 0) { clearTimeout(retryTimer); retryTimer = setTimeout(() => drain(), wait); return; }
    const entry = queue.shift();
    const id = nextId();
    inject = { id, entry, timer: setTimeout(() => onInjectTimeout(id), injectReplyMs) };
    entry.attempts++;
    stats.injected++;
    const toolOutput = entry.notice ? lossToolOutput(entry.items, canCall) : eventToolOutput(entry.event, canCall);
    const msg = { id, method: 'turn/start', params: { threadId: thread, input: [], toolOutput } };
    touch(thread);
    upstream.write(encodeFrame(JSON.stringify(msg), true));
    log('turn/start ' + id + ' for ' + label(entry) + ' (try ' + entry.attempts + ')');
  }

  // A turn/start with no reply in time may still run: it is never sent again.
  function onInjectTimeout(id) {
    if (!inject || inject.id !== id) return;
    const { entry } = inject;
    inject = null;
    forget(id);
    // Its turn may still start: nothing more goes until the server shows the thread idle.
    awaitIdle = true;
    lastActivity = Date.now();
    unknown(entry, 'its turn/start got no reply in ' + injectReplyMs + ' ms');
    setImmediate(drain);
  }

  // A refused turn/start. While a turn runs, or the TUI works elsewhere, it
  // waits and does not count as a try, however long that lasts. A refusal
  // while idle backs off; the third counted refusal gives up.
  function onRefused(entry, error) {
    log('turn/start for ' + label(entry) + ' refused: ' + JSON.stringify(error));
    if (refused) return drop(entry, 'refused: ' + JSON.stringify(error));
    if (busy()) {
      entry.attempts--; entry.busyRetries++;
      queue.unshift(entry);
      log(label(entry) + ' waits for the running turn to end');
      return;
    }
    if (entry.attempts < MAX_ATTEMPTS) {
      queue.unshift(entry);
      retryLater(retryBaseMs * 2 ** (entry.attempts - 1));
      return;
    }
    drop(entry, 'refused ' + entry.attempts + ' times; last: ' + JSON.stringify(error));
  }

  function offer(event) {
    if (!validEvent(event)) { stats.invalid++; log('invalid event dropped'); return 'invalid'; }
    if (!addressedTo(event.to, names)) { stats.wrongRecipient++; log('event ' + event.itemId + ' for ' + event.to.join(',') + ' dropped'); return 'wrong recipient'; }
    if (handledIds.has(event.itemId) || pendingIds.has(event.itemId)) { stats.duplicates++; log('duplicate ' + event.itemId + ' dropped'); return 'duplicate'; }
    if (refused) { lose(event, 'delivery stopped: ' + stats.stopped); return 'refused'; }
    pendingIds.add(event.itemId);
    queue.push({ event, attempts: 0, busyRetries: 0 });
    drain();
    return 'queued';
  }

  // What the TUI sends, observed before it is forwarded.
  function fromTui(msg) {
    if (['thread/start', 'thread/resume', 'thread/fork'].includes(msg.method)) {
      if (msg.method !== 'thread/start') return refuse('the TUI sent ' + msg.method);
      if (pendingStart !== undefined || thread || msg.id == null) return refuse('the TUI started a second thread');
      pendingStart = msg.id;
      return;
    }
    const named = msg.params?.threadId;
    if (thread && typeof msg.method === 'string' && typeof named === 'string' && named) {
      if (named !== thread) {
        if (elsewhere !== named) log('the TUI works on thread ' + named + ' (' + msg.method + '); delivery waits until it is back on ' + thread);
        elsewhere = named;
        elsewhereAt = Date.now();
        elsewhereTick = ++tick;
      } else if (elsewhere !== null) {
        log('the TUI is back on ' + thread + ' (' + msg.method + ')');
        clearElsewhere();
      }
    }
    if (TURN_STARTERS.has(msg.method) && typeof named === 'string' && named) {
      touch(named);
      if (msg.id != null && thread) {
        lastActivity = Date.now();
        if (named === thread) tuiTurnRequests.set(msg.id, msg.method);
        else foreignRequests.set(msg.id, { threadId: named, method: msg.method });
      }
    }
  }

  // What the server sends; returns false to swallow it.
  function fromServer(msg) {
    if (msg.method === undefined && msg.id !== undefined) {
      if (inject && msg.id === inject.id) {
        const { entry } = inject;
        clearTimeout(inject.timer);
        inject = null;
        touch(thread);
        if (msg.error) onRefused(entry, msg.error);
        else {
          const turn = msg.result?.turn, turnId = turn?.id;
          if (typeof turnId !== 'string' || !turnId) unknown(entry, 'its turn/start reply named no turn');
          else if (turn.status === 'failed') { unknown(entry, 'its turn ' + turnId + ' failed at once: ' + JSON.stringify(turn.error ?? null).slice(0, 200)); }
          else {
            stats.accepted++;
            if (!entry.notice) { pendingIds.delete(entry.event.itemId); handledIds.add(entry.event.itemId); }
            markActive(turnId);
            if (startedTurns.has(turnId)) turnStarted(entry, turnId);
            else validating.set(turnId, entry);
          }
        }
        setImmediate(drain);
        return false;
      }
      if (probes.has(msg.id)) { onProbe(msg.id, msg); return false; }
      // A late reply to the relay's own request is never the TUI's.
      if (abandoned.has(msg.id)) {
        abandoned.delete(msg.id);
        if (!msg.error && msg.result?.turn) touch(thread);
        log('late reply to ' + msg.id + ' dropped: ' + (msg.error ? 'refused' : 'turn ' + (msg.result?.turn?.id ?? 'none')));
        if (!msg.error) markActive(msg.result?.turn?.id);
        return false;
      }
      if (pendingStart !== undefined && msg.id === pendingStart) {
        pendingStart = undefined;
        const id = msg.result?.thread?.id;
        if (msg.error || typeof id !== 'string' || !id) refuse('the TUI thread/start failed');
        else if (!refused) { thread = id; stats.bound = true; stats.threadId = id; lastActivity = Date.now(); log('bound to thread ' + id); setImmediate(drain); }
      } else if (tuiTurnRequests.has(msg.id)) {
        const method = tuiTurnRequests.get(msg.id);
        tuiTurnRequests.delete(msg.id);
        touch(thread);
        lastActivity = Date.now();
        const turnId = msg.result?.turn?.id;
        const reviewThread = msg.result?.reviewThreadId;
        // A turn/start's turn runs on the thread it names, and a review's on
        // the thread its reply names. A review whose reply names none may run
        // on another thread; until its turn/started says where, it holds
        // delivery for a short while.
        if (!msg.error && typeof turnId === 'string') {
          if (method === 'turn/start') markActive(turnId);
          else if (typeof reviewThread === 'string' && reviewThread) { touch(reviewThread); trackForeign(turnId, reviewThread); }
          else if (!completedTurns.has(turnId) && !activeTurns.has(turnId) && !foreignTurns.has(turnId)) {
            awaitingStart.set(turnId, setTimeout(() => { awaitingStart.delete(turnId); drain(); }, AWAIT_START_MS));
          }
        }
        setImmediate(drain);
      } else if (foreignRequests.has(msg.id)) {
        // Work the TUI started on another thread: its turn holds delivery until
        // its turn/completed, or until that thread reads idle.
        const { threadId: on } = foreignRequests.get(msg.id);
        foreignRequests.delete(msg.id);
        touch(on);
        lastActivity = Date.now();
        const turnId = msg.result?.turn?.id;
        const reviewThread = msg.result?.reviewThreadId;
        const where = typeof reviewThread === 'string' && reviewThread ? reviewThread : on;
        if (!msg.error) { touch(where); trackForeign(turnId, where); }
        setImmediate(drain);
      }
      return true;
    }
    const p = msg.params;
    const turnId = p?.turn?.id;
    // Any notification about a thread makes an earlier status read of it stale.
    touch(p?.threadId);
    if ((msg.method === 'turn/started' || msg.method === 'turn/completed') && awaitingStart.has(turnId)) {
      clearTimeout(awaitingStart.get(turnId)); awaitingStart.delete(turnId);
      setImmediate(drain);
    }
    // An accepted turn counts once it is seen starting on the bound thread,
    // even after delivery stopped.
    if (msg.method === 'turn/started' && typeof turnId === 'string' && p.threadId === stats.threadId) {
      startedTurns.add(turnId);
      if (startedTurns.size > 64) startedTurns.delete(startedTurns.values().next().value);
      const entry = validating.get(turnId);
      if (entry) { validating.delete(turnId); turnStarted(entry, turnId); }
    }
    if (!thread || typeof p?.threadId !== 'string') return true;
    if (p.threadId !== thread) {
      // Work on another thread holds delivery until it ends.
      if (msg.method === 'turn/started' && typeof turnId === 'string') { trackForeign(turnId, p.threadId); lastActivity = Date.now(); }
      else if (msg.method === 'turn/completed') {
        if (typeof turnId === 'string') { completedTurns.add(turnId); if (completedTurns.size > 64) completedTurns.delete(completedTurns.values().next().value); }
        if (foreignTurns.delete(turnId)) setImmediate(drain);
      }
      else if (msg.method === 'thread/status/changed' && p.status?.type === 'idle') { clearForeign(p.threadId); setImmediate(drain); }
      else if (foreignTurns.size && [...foreignTurns.values()].includes(p.threadId)) lastActivity = Date.now();
      return true;
    }
    lastActivity = Date.now();
    if (msg.method === 'turn/started') markActive(turnId);
    else if (msg.method === 'turn/completed') { markCompleted(turnId); setImmediate(drain); }
    else if (msg.method === 'thread/status/changed') {
      statusActive = p.status?.type === 'active';
      // The server's own idle ends every turn the relay still tracks, so a lost end notification holds nothing.
      if (p.status?.type === 'idle') clearBound();
      if (!statusActive) setImmediate(drain);
    }
    return true;
  }

  function parse(payload) { try { const m = JSON.parse(payload.toString('utf8')); return m && typeof m === 'object' ? m : null; } catch { return null; } }

  let tuiClosed = false;
  function closeTui(reason) {
    if (!tui || tuiClosed) return;
    tuiClosed = true;
    log('TUI connection closed: ' + reason);
    // No reply comes on a closed connection: nothing is left to swallow.
    abandoned.clear();
    tui.destroy(); upstream?.destroy();
    upstreamReady = false;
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
    tuiUsed = true; tui = sock; stats.tuiConnected = true;
    sock.on('error', (e) => closeTui(e.message));
    sock.on('close', () => closeTui('closed'));
    readHead(sock, (err, head, rest) => {
      if (err) return closeTui(err.message);
      const [line, ...headers] = head.split('\r\n').filter(Boolean);
      if (!/^GET \S+ HTTP\/1\.1$/.test(line) || !headers.some((h) => /^upgrade:\s*websocket$/i.test(h))) {
        // The 'error' listener above already catches a write to a gone peer.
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
        // Frames from the server, gathered per message so one can be swallowed.
        let parts = [];
        const fromUp = new FrameReader((f) => {
          if (f.rsv) return closeTui('compressed frame from server');
          if (f.op >= 8) { sock.write(f.raw); return; }
          parts.push(f);
          if (!f.fin) return;
          const frames = parts; parts = [];
          const msg = frames[0].op === 1 ? parse(Buffer.concat(frames.map((x) => x.payload))) : null;
          if (msg && !fromServer(msg)) return;
          for (const x of frames) sock.write(x.raw);
        });
        let tuiParts = [];
        const fromTuiFrames = new FrameReader((f) => {
          if (f.rsv) return closeTui('compressed frame from TUI');
          if (f.op < 8) {
            tuiParts.push(f);
            tuiMidMessage = !f.fin;
            if (f.fin) {
              const frames = tuiParts; tuiParts = [];
              const msg = frames[0].op === 1 ? parse(Buffer.concat(frames.map((x) => x.payload))) : null;
              if (msg) fromTui(msg);
            }
          }
          up.write(f.raw);
          if (!tuiMidMessage) drain();
        });
        const guard = (fn) => (chunk) => { try { fn(chunk); } catch (e) { closeTui(e.message); } };
        upstreamReady = true; tuiUpgraded = true;
        for (const m of earlyWarnings.splice(0)) warnTui(m);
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
      let m; try { m = JSON.parse(line); } catch { stats.invalid++; return; }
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
    close() {
      if (closed) return;
      closed = true;
      // What is still queued or on its way is lost, and the final line names it.
      refuse('the relay closed', { disconnected: true });
      clearTimeout(retryTimer); clearTimeout(staleTimer);
      for (const t of awaitingStart.values()) clearTimeout(t);
      tui?.destroy(); upstream?.destroy();
      for (const c of eventConns) c.destroy();
      tuiServer.close(); eventServer.close();
      for (const p of [tuiSocket, eventSocket]) rmSync(p, { force: true });
    },
  };
}

// Sec-WebSocket-Accept for a key, for clients that check it.
export const acceptKey = (key) => createHash('sha1').update(key + '258EAFA5-E914-47DA-95CA-C5AB0DC11B65').digest('base64');
