// The relay between one stock Codex TUI (`codex --remote unix://tui.sock`) and
// its private `codex app-server --listen unix://as.sock`. It forwards the
// WebSocket frames both ways unchanged, binds the thread the TUI itself
// started, and starts one turn on that thread for each board event addressed
// to the recipient, on the TUI's own upstream connection. The turn's
// notifications reach the TUI as its own; the relay swallows only the reply to
// its own request.

import net from 'node:net';
import { createHash, randomBytes } from 'node:crypto';
import { chmodSync, rmSync } from 'node:fs';
import { createInterface } from 'node:readline';
import { addressedTo, eventToolOutput, lossToolOutput, nameSet, validEvent } from './board-event.mjs';

const MAX_HEAD = 64 * 1024;
const MAX_ATTEMPTS = 3;
// The first pause after a refusal; each later one doubles.
const RETRY_BASE_MS = 1000;
// A thread that looks busy but sends nothing for this long may have lost its
// end notification: one turn/start is tried anyway.
const STALE_BUSY_MS = 60000;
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

export async function startRelay({ tuiSocket, upstreamSocket, eventSocket, recipient, recipients, log = () => {}, retryBaseMs = RETRY_BASE_MS, staleBusyMs = STALE_BUSY_MS, lossNotices = true }) {
  const names = nameSet(recipients ?? recipient);
  if (!names) throw new Error('relay needs a recipient');
  const stats = { bound: false, threadId: null, refused: null, stopped: null, stoppedAt: null, injected: 0, delivered: 0, duplicates: 0, wrongRecipient: 0, invalid: 0, failed: 0, lost: [], unread: [], unreadCount: 0, rejectedConnections: 0, tuiConnected: false, notices: 0 };
  // Dedup is by item id, and only once a turn/start for it was accepted. The
  // serve hands an item over once per session, so an item that failed here is
  // not offered again: the TUI is told to read it by hand.
  const deliveredIds = new Set();
  const pendingIds = new Set();
  const queue = [];
  const activeTurns = new Set();
  const completedTurns = new Set();
  // TUI requests that start work on the bound thread, by id: their method.
  const tuiTurnRequests = new Map();
  // Turns a TUI request started that may run on another thread, by turn id: a timer.
  const awaitingStart = new Map();
  let pendingStart, thread, refused = false, statusActive = false;
  let inject = null, seq = 0, retryTimer = null, retryAt = 0, staleTimer = null, lastActivity = 0;
  let notice = null, noticesQueued = 0;
  const earlyWarnings = [];
  let tui = null, upstream = null, upstreamReady = false, tuiMidMessage = false, tuiUsed = false, tuiUpgraded = false, closed = false;
  const eventConns = new Set();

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
      + '), and the board does not send it here again. Read it with hylla_card_get (card_id ' + cardId
      + ', include_threads true), then ack it with hylla_card_ack (card_key ' + cardId + ', item_id ' + itemId + ').');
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

  // An item the tee could not read back, or that named none of this session's
  // names: it never reached the relay's queue.
  function unread(n) {
    if (!n || typeof n.cardId !== 'string' || !n.cardId || typeof n.itemId !== 'string' || !n.itemId) { stats.invalid++; return; }
    const why = typeof n.reason === 'string' && n.reason ? n.reason : 'not read';
    if (deliveredIds.has(n.itemId) || pendingIds.has(n.itemId)) { log('item ' + n.itemId + ' already here; ignored: ' + why); return; }
    stats.unreadCount++;
    if (stats.unread.length < 100) stats.unread.push(n.itemId);
    log('item ' + n.itemId + ' on card ' + n.cardId + ' not read: ' + why);
    warnUnread(n.cardId, n.itemId, why);
    noticeLoss(n.cardId, n.itemId, why);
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
    // With the connection gone, a turn/start on its way gets no reply. Without
    // a disconnect, its reply still says whether it was delivered.
    if (disconnected && inject) { const entry = inject.entry; inject = null; drop(entry, reason + ' while its turn/start was on its way'); }
    for (const entry of queue.splice(0)) drop(entry, reason);
  }

  // Work in flight that a reply or a short timer ends.
  const inFlight = () => !!inject || tuiTurnRequests.size > 0 || awaitingStart.size > 0;
  // A turn the thread reports, which only its end notification ends.
  const threadBusy = () => activeTurns.size > 0 || statusActive;
  const busy = () => inFlight() || threadBusy();
  const markActive = (id) => { if (typeof id === 'string' && !completedTurns.has(id)) activeTurns.add(id); };
  const markCompleted = (id) => {
    activeTurns.delete(id);
    completedTurns.add(id);
    // Only a late turn/started for a recent turn needs this; keep it small.
    if (completedTurns.size > 64) completedTurns.delete(completedTurns.values().next().value);
  };

  const label = (entry) => entry.notice ? 'the loss notice for ' + entry.items.map((i) => i.itemId).join(', ') : 'item ' + entry.event.itemId;

  // The backoff after a refusal while the thread was idle.
  function retryLater(ms) {
    retryAt = Date.now() + ms;
    clearTimeout(retryTimer); retryTimer = setTimeout(() => drain(), ms);
  }

  // While the thread looks busy, a timer checks that it still sends something.
  // If it sent nothing for staleBusyMs, its end notification may be lost, so one
  // turn/start is tried; the next such try waits another staleBusyMs.
  function armStale() {
    if (staleTimer || closed || refused) return;
    staleTimer = setTimeout(() => {
      staleTimer = null;
      if (closed || refused || queue.length === 0) return;
      if (!threadBusy()) return drain();
      const quiet = Date.now() - lastActivity;
      if (inFlight() || quiet < staleBusyMs) return armStale();
      log('the thread looks busy but sent nothing for ' + Math.round(quiet / 1000) + ' s; trying once');
      lastActivity = Date.now();
      drain(true);
    }, Math.max(50, lastActivity + staleBusyMs - Date.now()));
  }

  // stale: the thread looks busy but has been quiet; nothing of the relay's
  // own or the TUI's may still be in flight.
  function drain(stale = false) {
    if (closed || refused || !thread || !upstreamReady || tuiMidMessage || inFlight() || queue.length === 0) return;
    if (!stale && threadBusy()) return armStale();
    const wait = retryAt - Date.now();
    if (wait > 0) { clearTimeout(retryTimer); retryTimer = setTimeout(() => drain(), wait); return; }
    const entry = queue.shift();
    const id = PRIVATE_ID + (++seq);
    inject = { id, entry, stale };
    entry.attempts++;
    stats.injected++;
    const toolOutput = entry.notice ? lossToolOutput(entry.items) : eventToolOutput(entry.event);
    const msg = { id, method: 'turn/start', params: { threadId: thread, input: [], toolOutput } };
    upstream.write(encodeFrame(JSON.stringify(msg), true));
    log('turn/start ' + id + ' for ' + label(entry) + ' (try ' + entry.attempts + (stale ? ', the thread looked stale' : '') + ')');
  }

  // A refused turn/start. While the thread is busy it waits for idle and does
  // not count as a try, however long the turn runs. A refusal while idle backs
  // off. A refused try on a thread that only looked busy counts, and the next
  // one waits another quiet period, so an item that is always refused is lost
  // and named, never left at the head of the queue. The third counted refusal
  // gives up.
  function onRefused(entry, error, stale) {
    log('turn/start for ' + label(entry) + ' refused: ' + JSON.stringify(error));
    if (refused) return drop(entry, 'refused: ' + JSON.stringify(error));
    // A stale try counts unless the TUI started work meanwhile.
    if (stale ? inFlight() : busy()) {
      entry.attempts--; entry.busyRetries++;
      queue.unshift(entry);
      log(label(entry) + ' waits for the running turn to end');
      return;
    }
    if (entry.attempts < MAX_ATTEMPTS) {
      queue.unshift(entry);
      if (stale && threadBusy()) log(label(entry) + ' waits for another quiet period');
      else retryLater(retryBaseMs * 2 ** (entry.attempts - 1));
      return;
    }
    drop(entry, 'refused ' + entry.attempts + ' times; last: ' + JSON.stringify(error));
  }

  function offer(event) {
    if (!validEvent(event)) { stats.invalid++; log('invalid event dropped'); return 'invalid'; }
    if (!addressedTo(event.to, names)) { stats.wrongRecipient++; log('event ' + event.itemId + ' for ' + event.to.join(',') + ' dropped'); return 'wrong recipient'; }
    if (deliveredIds.has(event.itemId) || pendingIds.has(event.itemId)) { stats.duplicates++; log('duplicate ' + event.itemId + ' dropped'); return 'duplicate'; }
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
    } else if (TURN_STARTERS.has(msg.method) && msg.id != null && thread && msg.params?.threadId === thread) {
      tuiTurnRequests.set(msg.id, msg.method);
    }
  }

  // What the server sends; returns false to swallow it.
  function fromServer(msg) {
    if (msg.method === undefined && msg.id !== undefined) {
      if (inject && msg.id === inject.id) {
        const { entry, stale } = inject;
        inject = null;
        if (msg.error) onRefused(entry, msg.error, stale);
        else {
          // Accepted while it looked busy: that busy state was stale.
          if (stale) { activeTurns.clear(); statusActive = false; log('a stale busy state was cleared'); }
          if (entry.notice) stats.notices++;
          else {
            pendingIds.delete(entry.event.itemId);
            deliveredIds.add(entry.event.itemId);
            stats.delivered++;
          }
          markActive(msg.result?.turn?.id);
        }
        setImmediate(drain);
        return false;
      }
      // A late reply to the relay's own request is never the TUI's.
      if (typeof msg.id === 'string' && msg.id.startsWith(PRIVATE_ID)) return false;
      if (pendingStart !== undefined && msg.id === pendingStart) {
        pendingStart = undefined;
        const id = msg.result?.thread?.id;
        if (msg.error || typeof id !== 'string' || !id) refuse('the TUI thread/start failed');
        else if (!refused) { thread = id; stats.bound = true; stats.threadId = id; lastActivity = Date.now(); log('bound to thread ' + id); setImmediate(drain); }
      } else if (tuiTurnRequests.has(msg.id)) {
        const method = tuiTurnRequests.get(msg.id);
        tuiTurnRequests.delete(msg.id);
        const turnId = msg.result?.turn?.id;
        // A turn/start's turn runs on the thread it names. Another request's
        // turn (a review) may run on another thread: it counts only once its
        // turn/started names the bound thread.
        if (!msg.error && typeof turnId === 'string') {
          if (method === 'turn/start') markActive(turnId);
          else if (!completedTurns.has(turnId) && !activeTurns.has(turnId)) {
            awaitingStart.set(turnId, setTimeout(() => { awaitingStart.delete(turnId); drain(); }, AWAIT_START_MS));
          }
        }
        setImmediate(drain);
      }
      return true;
    }
    const p = msg.params;
    if ((msg.method === 'turn/started' || msg.method === 'turn/completed') && awaitingStart.has(p?.turn?.id)) {
      clearTimeout(awaitingStart.get(p.turn.id)); awaitingStart.delete(p.turn.id);
      if (p.threadId !== thread) setImmediate(drain);
    }
    if (!thread || p?.threadId !== thread) return true;
    lastActivity = Date.now();
    if (msg.method === 'turn/started') markActive(p.turn?.id);
    else if (msg.method === 'turn/completed') { markCompleted(p.turn?.id); setImmediate(drain); }
    else if (msg.method === 'thread/status/changed') { statusActive = p.status?.type === 'active'; if (!statusActive) setImmediate(drain); }
    return true;
  }

  function parse(payload) { try { const m = JSON.parse(payload.toString('utf8')); return m && typeof m === 'object' ? m : null; } catch { return null; } }

  let tuiClosed = false;
  function closeTui(reason) {
    if (!tui || tuiClosed) return;
    tuiClosed = true;
    log('TUI connection closed: ' + reason);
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
