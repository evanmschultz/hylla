// The relay between one stock Codex TUI (`codex --remote unix://tui.sock`) and
// its private `codex app-server --listen unix://as.sock`. It forwards the TUI's
// WebSocket frames both ways unchanged and binds the thread the TUI itself
// started. For each board item addressed to the session it queues one fixed
// line on that thread with `thread/queue/add`, on a connection of its own to
// the app-server: Codex runs the line as a turn when the thread is free. The
// relay writes nothing on the TUI's connection but warnings.
//
// It keeps two states apart. A line's submission state (adding, queued,
// unknown, started, draining, removed, mayRun, lost) comes from the
// app-server alone: its queue/add reply, its delete reply, and the
// item/started user message on the bound thread, or on the thread it left,
// whose clientId is the line's own (this launch's random token and the item
// id). A matching start is the strongest evidence: it makes the line started
// for good, whatever any reply, timeout, refusal or drain says before or after
// it. Every change of state goes through setState() or noteStart(), and the
// stats the final line reads are kept by classify() alone. Receipts (the
// model's acks, seen through the tee) are counted on their own and never move
// a line; only a verified receipt clears a started line's outstanding ack.
// Only a connection on the event socket that began with the tee's hello may
// hand it items or acks.

import net from 'node:net';
import { randomBytes } from 'node:crypto';
import { chmodSync, rmSync } from 'node:fs';
import { createInterface } from 'node:readline';
import { addressedTo, nameSet, printable, queueLine, queueMessageId, readAckAdvice, boardId, safeId, validEvent, verified } from './board-event.mjs';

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
// An ack for an item the relay has not recorded yet waits this long, and at
// most this many wait at once, for the item: past either it is judged as
// another item's.
const ACK_HOLD_MS = 60000;
const MAX_HELD_ACKS = 1000;
// Item records a session keeps, in every state. Past it the oldest finished
// records go. When this many lines are still unsettled (waiting, on their way,
// queued, unknown or draining), a new item is not queued: it is lost, and named
// as any lost item is. Each id set, and the map of item ids to cards that acks
// are judged by, keeps ten times as many ids; past that the oldest id that has
// no record goes.
const MAX_RECORDS = 1000;
// Submission states in which a line may still sit in a thread's queue.
const IN_QUEUE = new Set(['queued', 'unknown']);
// Submission states that end a record: nothing more happens to its line.
// Every other state is unsettled.
const FINISHED = new Set(['lost', 'unread', 'started', 'removed', 'mayRun']);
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
export async function startRelay({ tuiSocket, upstreamSocket, eventSocket, recipient, recipients, log = () => {}, queueReplyMs = QUEUE_REPLY_MS, connectMs = CONNECT_MS, drainMs = DRAIN_MS, canCall = () => true, maxRecords = MAX_RECORDS, ackHoldMs = ACK_HOLD_MS }) {
  const names = nameSet(recipients ?? recipient);
  if (!names) throw new Error('relay needs a recipient');
  // queued: lines the server put in the thread's queue. acked: items the model
  // acked through the board server, each with a receipt that names an item the
  // relay handled, its card and one of the session's names. A queued line is
  // not a read: only an ack says the model read an item. ackOther: acks whose
  // receipt names another item, card or recipient: not counted as acked.
  // ackUnreadable: acks whose successful reply the tee could not read a whole
  // receipt from (receipt id, card, item and recipient): not counted as acked,
  // and dropped once the item is acked.
  // An ack for an item already acked is ignored.
  // removed: queued lines the relay took out of the queue of a thread the TUI
  // left, before they ran. mayRun: lines of such a thread the relay could not
  // take out, or whose state it does not know. rejectedLines: lines on the
  // event socket from a connection that is not the tee's.
  const stats = { bound: false, threadId: null, refused: null, stopped: null, stoppedAt: null, queueRefused: null, queued: 0, queuedIds: [], acked: 0, ackedIds: [], ackOther: 0, ackOtherIds: [], ackUnreadable: 0, ackUnreadableIds: [], duplicates: 0, wrongRecipient: 0, notForUs: 0, notForUsItems: [], ackable: [], failed: 0, lost: [], unknown: 0, unknownIds: [], unread: [], unreadCount: 0, removed: [], removedCount: 0, mayRun: [], mayRunCount: 0, startedLeft: [], startedLeftCount: 0, ackableOver: 0, notAckedTrimmed: 0, capUntracked: 0, resent: 0, rejectedConnections: 0, rejectedLines: 0, cards: {} };
  // The session's board name: a board batch ack names it as its author.
  const author = [...names][0];
  const noteCard = (itemId, cardId) => { if (Object.keys(stats.cards).length < 500 && typeof cardId === 'string' && cardId) stats.cards[itemId] = cardId; };
  const privateId = PRIVATE_ID + randomBytes(6).toString('hex') + '-';
  // This launch's part of every line's clientUserMessageId.
  const token = randomBytes(12).toString('hex');
  // Items that were queued, lost or may have been queued: never sent again. The
  // serve hands an item over once per session, so a lost item is not offered
  // again either: the TUI is told how to reach it.
  const handledIds = new Set();
  const pendingIds = new Set();
  const unreadIds = new Set();
  const ackedIds = new Set();
  const notForUsIds = new Set();
  // Unreadable acks by item id: an item acked later is not named as unreadable.
  const unreadableAcks = new Map();
  // Acks waiting for their item to be recorded, oldest first.
  let held = [];
  // The card of every item the relay was handed, by item id: an ack is judged
  // by it, so an ack for an item whose record is gone still counts.
  const cardOf = new Map();
  // Each set, cardOf and unreadableAcks keep at most maxIds ids. Past that the oldest id
  // with no record goes: an id is never dropped while its record exists.
  const maxIds = maxRecords * 10;
  function capIds(ids) {
    if (ids.size <= maxIds) return;
    for (const id of ids.keys()) if (!records.has(id)) { ids.delete(id); return; }
  }
  const addId = (set, id) => { set.add(id); capIds(set); };
  // Ids the final line counts but cannot name: verified items to ack past the
  // ackable list's cap, and lines that ran unacked whose records went at the
  // record cap. Each keeps at most maxIds ids; an ack that counts takes its id
  // out. Past maxIds the oldest id goes but is still counted, in its stat and
  // in stats.capUntracked: an ack for it can no longer take it out, so the
  // count is then an upper bound, and the final line says "up to".
  function cappedCount(key) {
    const ids = new Set();
    let untracked = 0;
    const set = () => { stats[key] = ids.size + untracked; };
    return {
      add(id) {
        if (ids.has(id)) return;
        ids.add(id);
        if (ids.size > maxIds) { ids.delete(ids.values().next().value); untracked++; stats.capUntracked++; }
        set();
      },
      take(id) { if (ids.delete(id)) set(); },
    };
  }
  const ackableOver = cappedCount('ackableOver'), trimmedNotAcked = cappedCount('notAckedTrimmed');
  // Each item the relay was handed, by item id: ids and states only, never the
  // item's text. cardId and kind say how to read and ack it; unverified is
  // true when the item was not read back, as verified() reads it; state is its
  // line's submission state; thread, clientId and submissionId (the queued
  // submission id the relay's own queue/add reply named) say which line in
  // which queue is the relay's. ran: a matching item/started was seen; it never
  // goes back. afterLeave: that start came on the thread after the TUI left it.
  // addUnknown: the relay cannot know whether its queue/add queued the line.
  // drained: a drain set out to take the line out. named: a drain warning
  // named it. told: a warning said it did not, or may not, reach the model.
  // tags: what classify() last counted it as in the stats.
  const records = new Map();
  function record(e, state) {
    let r = records.get(e.itemId);
    if (!r) {
      r = { itemId: e.itemId, cardId: e.cardId, kind: typeof e.kind === 'string' ? e.kind.slice(0, 50) : null, unverified: !verified(e), state, thread: null, clientId: null, submissionId: null, ran: false, afterLeave: false, addUnknown: false, drained: false, named: false, told: false, tags: [] };
      records.set(e.itemId, r);
      if (typeof e.cardId === 'string' && e.cardId) { cardOf.delete(e.itemId); cardOf.set(e.itemId, e.cardId); capIds(cardOf); }
    }
    setState(r, state);
    trim();
    releaseHeld(e.itemId);
    return r;
  }

  // The stats each tag of classify() is counted in: a count and a list of at
  // most 100 ids.
  const TAG_STATS = { queued: ['queued', 'queuedIds'], unknown: ['unknown', 'unknownIds'], lost: ['failed', 'lost'], unread: ['unreadCount', 'unread'], removed: ['removedCount', 'removed'], mayRun: ['mayRunCount', 'mayRun'], startedLeft: ['startedLeftCount', 'startedLeft'] };
  // Tags of a line that may not have reached the model: a verified one is
  // named as one to ack.
  const ACKABLE_TAGS = new Set(['unknown', 'lost', 'removed', 'mayRun']);
  // The one judge of what the final line says of a line. A line seen starting
  // (ran) reached the queue and ran: it is queued, and named as started on the
  // old thread when it started after the TUI left; no add, delete, timeout,
  // refusal or drain outcome makes it lost, unknown, removed or one that may
  // run. Otherwise its add reply says whether it was queued (a submission id)
  // or is unknown, and its state says whether it was lost, not read, taken out
  // or may still run.
  function classify(r) {
    if (r.ran) return r.afterLeave ? ['queued', 'startedLeft'] : ['queued'];
    const tags = [];
    if (r.submissionId) tags.push('queued');
    if (r.addUnknown) tags.push('unknown');
    if (['lost', 'unread', 'removed', 'mayRun'].includes(r.state)) tags.push(r.state);
    return tags;
  }
  // The ack a line still owes: a line that ran, or sits queued, until a
  // verified receipt for its item counts. Nothing else clears it.
  const outstanding = (r) => (r.ran || (r.state === 'queued' && !!r.submissionId)) && !ackedIds.has(r.itemId);
  // Moves the line's counts in the stats to what classify() says now.
  function account(r) {
    const now = classify(r);
    for (const tag of r.tags) {
      if (now.includes(tag)) continue;
      const [count, list] = TAG_STATS[tag];
      stats[count]--;
      const at = stats[list].indexOf(r.itemId);
      if (at >= 0) stats[list].splice(at, 1);
    }
    for (const tag of now) {
      if (r.tags.includes(tag)) continue;
      const [count, list] = TAG_STATS[tag];
      stats[count]++;
      if (stats[list].length < 100) stats[list].push(r.itemId);
      noteCard(r.itemId, r.cardId);
      if (ACKABLE_TAGS.has(tag)) noteAckable(r);
    }
    r.tags = now;
  }
  // Every change of a line's submission state goes through here. A line that
  // ran stays started, whatever the outcome says.
  function setState(r, state) {
    if (!r.ran) r.state = state;
    account(r);
  }
  // A matching item/started on the bound thread or on the thread the TUI left:
  // the line is started for good. A line a warning already named as lost,
  // unknown, removed or one that may run is named again, as started.
  function noteStart(r, t) {
    if (r.ran) return;
    const before = r.state;
    r.ran = true;
    r.state = 'started';
    if (refused && t === leftThread) r.afterLeave = true;
    log('item ' + r.itemId + ' started on thread ' + t + (before === 'adding' ? ' before its queue/add reply' : '') + (r.afterLeave ? ', after the TUI left it' : ''));
    account(r);
    if (!r.told && !r.named) return;
    r.named = true;
    warnTui('Hylla board item ' + r.itemId + ' on card ' + r.cardId + ' started ' + (r.afterLeave ? 'on the old thread, the one this terminal left' : 'on this thread')
      + ', though it was named before as ' + ({ lost: 'not queued', removed: 'removed from the Codex queue', mayRun: 'one that may run on the old thread' }[before] ?? 'one that may not have reached the model') + '. ' + advice(r, { ifNotAcked: true }));
  }
  // The oldest finished records go once there are more than maxRecords. offer()
  // keeps the unsettled ones at most maxRecords.
  const unsettled = () => { let n = 0; for (const r of records.values()) if (!FINISHED.has(r.state)) n++; return n; };
  function trim() {
    if (records.size <= maxRecords) return;
    for (const [id, r] of records) {
      if (records.size <= maxRecords) break;
      if (!FINISHED.has(r.state)) continue;
      // A line that ran and is not acked leaves notAcked() with its record: the
      // final line says how many, as it can no longer name them.
      if (outstanding(r)) trimmedNotAcked.add(id);
      records.delete(id);
    }
  }
  // The tee processes that said hello on the event socket, by pid.
  const teePids = new Set();
  // Items waiting for the bound thread or for the relay's connection.
  const waiting = [];
  // The relay's own connection to the app-server, and its one queue/add on its way.
  let ctl = null, sending = null, seq = 0;
  // leftThread: the thread the TUI left; its lines' starts are still watched
  // while the drain runs.
  let pendingStart, thread, leftThread = null, refused = false, queueWarned = false, draining = null;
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
  const lineOf = (e) => queueLine(e.cardId, e.itemId, canCall, { kind: e.kind, author, names: [...names] });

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
  // Past the list's cap such an item is kept in a capped id set, counted in
  // ackableOver for the final line, until an ack for it counts.
  function noteAckable(e) {
    if (!verified(e) || ackedIds.has(e.itemId) || stats.ackable.includes(e.itemId)) return;
    if (stats.ackable.length < 100) stats.ackable.push(e.itemId);
    else ackableOver.add(e.itemId);
  }
  const advice = (e, opts = {}) => readAckAdvice(e.cardId, e.itemId, canCall, { verified: verified(e), author, kind: e.kind, ...opts });

  // quiet: the caller names the item in the one warning of its cause.
  // A line seen starting is not lost, whatever the cause says.
  function lose(event, why, { quiet = false } = {}) {
    pendingIds.delete(event.itemId);
    addId(handledIds, event.itemId);
    const r = record(event, 'lost');
    if (r.ran) { log('item ' + event.itemId + ' started on thread ' + r.thread + ', so it is not lost: ' + why); return; }
    r.told = true;
    log('item ' + event.itemId + ' not queued: ' + why);
    if (!quiet) warnTui('Hylla board item ' + event.itemId + ' on card ' + event.cardId + ' did not reach this terminal (' + String(why).slice(0, 200)
      + '), and the board does not send it here again. ' + advice(event));
  }
  // The items one cause lost, each with its advice, for that cause's one warning.
  const lostText = (events) => events.map((e) => ' Item ' + e.itemId + ' on card ' + e.cardId + ' did not reach this terminal, and the board does not send it here again. ' + advice(e)).join('');

  // A queue/add whose fate the relay cannot know: its line may or may not be
  // queued on thread t. It is never sent again, and the person is told to check the item.
  function unknown(event, why, t) {
    pendingIds.delete(event.itemId);
    addId(handledIds, event.itemId);
    noteCard(event.itemId, event.cardId);
    const r = records.get(event.itemId) ?? record(event, 'unknown');
    if (t) r.thread = t;
    // It may sit in thread t's queue, under no submission id the relay knows.
    r.addUnknown = true;
    setState(r, 'unknown');
    // A line the app-server showed starting reached the queue and ran: the
    // classifier counts it queued and its ack outstanding, whatever became of its reply.
    if (r.ran) { log('item ' + event.itemId + ' started on thread ' + r.thread + ' before ' + why + '; it is not sent again'); return; }
    r.told = true;
    log('item ' + event.itemId + ' unknown: ' + why + '; its line may or may not be queued, and is not sent again');
    warnTui('Hylla board item ' + event.itemId + ' on card ' + event.cardId + ' may or may not have reached the model (' + String(why).slice(0, 200)
      + '); it is not sent again. ' + advice(event, { ifNotAcked: true }));
  }

  // An item the tee could not read back, or read back unconfirmed: nothing is
  // queued for it, as only a read-back says it is addressed here.
  function unread(n) {
    if (!n || typeof n.cardId !== 'string' || !n.cardId || typeof n.itemId !== 'string' || !n.itemId) { log('an unread notice with no card or item id dropped'); return; }
    const why = typeof n.reason === 'string' && n.reason ? n.reason : 'not read';
    if (handledIds.has(n.itemId) || pendingIds.has(n.itemId) || unreadIds.has(n.itemId)) { log('item ' + n.itemId + ' already here; ignored: ' + why); return; }
    addId(unreadIds, n.itemId);
    record({ itemId: n.itemId, cardId: n.cardId, kind: n.kind, unverified: why }, 'unread');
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
    if (itemId) addId(notForUsIds, itemId);
    const to = Array.isArray(n?.to) ? n.to.filter((x) => typeof x === 'string' && x).map((x) => x.slice(0, 100)).slice(0, 20) : [];
    stats.notForUs++;
    if (stats.notForUsItems.length < 100) stats.notForUsItems.push({ itemId: itemId ?? 'unknown', to });
    if (itemId) noteCard(itemId, n?.cardId);
    log('not for us: item ' + String(n?.itemId) + ' on card ' + String(n?.cardId) + ': ' + String(n?.reason ?? '').slice(0, 200));
    warnTui('Hylla board item ' + (itemId ?? 'unknown') + ' on card ' + String(n?.cardId ?? 'unknown') + ' is not for this session: it is addressed to '
      + (to.length ? to.join(',') : 'no name') + ', none of ' + [...names].join(',') + '; add --alias if one is ours.');
  }

  // The model acked an item through the board server, as the tee saw it. The
  // serve itself refuses an ack for an item not addressed to the session. Its
  // receipt's recipient is the acking session: the serve's own channel author.
  // So an ack counts only when the receipt names an item the relay was handed,
  // that item's card, and one of the session's names as the session that acked.
  // A receipt the tee could not read from a successful reply is counted apart,
  // as unreadable. A receipt is not a submission state: an ack never says that
  // a queued line started, so a line acked by another route is still taken out
  // of a thread the TUI left.
  // An ack for an item already counted as acked is ignored, whatever it says.
  // An ack that names an item the relay has not recorded yet is held until the
  // item is recorded, at most ackHoldMs and MAX_HELD_ACKS at once; past that it
  // is judged as another item's.
  function acked(n) {
    if (typeof n?.itemId !== 'string' || !n.itemId) return;
    if (ackedIds.has(n.itemId)) { log('an ack for item ' + n.itemId + ', already acked, ignored'); return; }
    const r = n.receipt;
    // Every ack route's receipt names a receipt id, a card, an item and a
    // recipient; one missing any of them is as unreadable as none.
    const whole = !!r && typeof r === 'object' && ['receiptId', 'cardId', 'itemId', 'recipient'].every((k) => typeof r[k] === 'string' && r[k].length > 0);
    if (!whole) {
      stats.ackUnreadable++;
      if (stats.ackUnreadableIds.length < 100) stats.ackUnreadableIds.push(n.itemId);
      unreadableAcks.set(n.itemId, (unreadableAcks.get(n.itemId) ?? 0) + 1);
      capIds(unreadableAcks);
      log('an ack whose receipt the tee could not read, or that misses its receipt id, card, item or recipient: item ' + n.itemId);
      return;
    }
    if (!cardOf.has(n.itemId) && !closed) return hold(n);
    judge(n);
  }
  function judge(n) {
    if (ackedIds.has(n.itemId)) { log('an ack for item ' + n.itemId + ', already acked, ignored'); return; }
    const r = n.receipt, card = cardOf.get(n.itemId);
    const ok = r.itemId === n.itemId && typeof card === 'string' && r.cardId === card && typeof r.recipient === 'string' && names.has(r.recipient);
    if (!ok) {
      stats.ackOther++;
      if (stats.ackOtherIds.length < 100) stats.ackOtherIds.push(n.itemId);
      log('an ack for another item or recipient: item ' + n.itemId + ', receipt ' + String(JSON.stringify(r ?? null)).slice(0, 200));
      return;
    }
    addId(ackedIds, n.itemId);
    stats.acked++;
    noteCard(n.itemId, card);
    if (stats.ackedIds.length < 100) stats.ackedIds.push(n.itemId);
    const at = stats.ackable.indexOf(n.itemId);
    if (at >= 0) stats.ackable.splice(at, 1);
    ackableOver.take(n.itemId);
    trimmedNotAcked.take(n.itemId);
    // Unreadable acks that came before for this item are not named beside it.
    const before = unreadableAcks.get(n.itemId);
    if (before) {
      unreadableAcks.delete(n.itemId);
      stats.ackUnreadable = Math.max(0, stats.ackUnreadable - before);
      stats.ackUnreadableIds = stats.ackUnreadableIds.filter((id) => id !== n.itemId);
    }
    log('the model acked item ' + n.itemId);
  }
  function hold(n) {
    if (held.length >= MAX_HELD_ACKS) { const old = held.shift(); clearTimeout(old.timer); log('the most held acks reached; the oldest judged now'); judge(old.n); }
    const h = { n, timer: null };
    h.timer = setTimeout(() => { const at = held.indexOf(h); if (at < 0) return; held.splice(at, 1); log('an ack for item ' + n.itemId + ' waited ' + ackHoldMs + ' ms for its item'); judge(n); }, ackHoldMs);
    h.timer.unref?.();
    held.push(h);
    log('an ack for item ' + n.itemId + ' held until the item is recorded');
  }
  // The held acks for an item now recorded, or every held ack at close, are judged.
  function releaseHeld(itemId) {
    if (!held.length) return;
    const now = itemId === undefined ? held.splice(0) : held.filter((h) => h.n.itemId === itemId);
    if (itemId !== undefined) held = held.filter((h) => h.n.itemId !== itemId);
    for (const h of now) { clearTimeout(h.timer); judge(h.n); }
  }

  // Queueing stops for good: the TUI left its thread, or the relay closed.
  // Items still waiting are lost. Lines already in the old thread's queue that
  // have not started are taken out of it (drain), so none runs out of sight.
  function refuse(reason, { disconnected = false } = {}) {
    if (!refused) {
      const old = thread;
      leftThread = old ?? null;
      refused = true; thread = undefined; stats.bound = false; stats.stopped = reason; stats.stoppedAt = Date.now();
      if (!disconnected) stats.refused = reason;
      log('binding refused: ' + reason);
      if (!disconnected) warnTui('Hylla board items no longer reach this terminal: ' + reason + '. Start codex-board again to receive them.');
      if (old && !closed) draining = drain(old, reason).catch((e) => log('drain failed: ' + e.message));
    }
    for (const e of waiting.splice(0)) lose(e, 'queueing stopped: ' + reason);
  }

  // Takes every line the relay queued on the old thread that has not started
  // out of Codex's queue with thread/queue/delete. The
  // lines already known to be queued go first, as Codex may start one at any
  // moment; a queue/add on its way is waited for after, and its line taken out
  // too. A line it cannot take out, or whose state it does not know, may run on
  // the old thread.
  async function drain(old, reason) {
    const until = Date.now() + drainMs;
    const left = () => Math.max(0, until - Date.now());
    const items = [];
    // The line whose queue/add is on its way when queueing stops: whatever its
    // reply or its start says, the drain judges and names it.
    const inFlight = sending ? records.get(sending.event.itemId) : null;
    await takeOut(old, items, left);
    // A queue/add on its way: its outcome says whether its line is in the queue.
    if (sending) { let t; await Promise.race([sending.done, new Promise((r) => { t = setTimeout(r, left()); })]); clearTimeout(t); }
    if (sending) { const { event, conn } = sending; sending = null; unknown(event, 'its queue/add got no reply before queueing stopped', old); conn.end('its queue/add got no reply'); }
    await takeOut(old, items, left);
    if (inFlight && !items.includes(inFlight)) items.push(inFlight);
    finishDrain(items, reason);
  }

  // One pass of the drain over the old thread's lines still queued or unknown,
  // whatever the model acked; each is added to items. A line is deleted by the
  // queued submission id the relay's own queue/add reply named: the app-server
  // gives that id to one entry only, so no entry another client queued is ever
  // deleted, and no queue list is needed. A delete the app-server does not
  // confirm, or a line with no such id, may run on the old thread, and is named.
  async function takeOut(old, items, left) {
    const mine = [...records.values()].filter((r) => r.thread === old && IN_QUEUE.has(r.state));
    if (!mine.length || closed) return;
    items.push(...mine);
    for (const r of mine) { r.drained = true; setState(r, 'draining'); }
    const c = ctl && !ctl.gone ? ctl : openCtl();
    let ok = c.ready;
    if (!ok) { let t; ok = await Promise.race([c.readyP, new Promise((r) => { t = setTimeout(() => r(false), left()); })]); clearTimeout(t); }
    for (const r of mine) {
      if (closed || r.state !== 'draining' || !ok) continue;
      if (!r.submissionId) { setState(r, 'mayRun'); log('item ' + r.itemId + ' not deleted: its queue/add reply named no queued submission'); continue; }
      const res = await request(c, 'thread/queue/delete', { threadId: old, queuedSubmissionId: r.submissionId }, left());
      // A start seen while the delete was on its way wins: the line ran.
      if (r.state !== 'draining') continue;
      const deleted = res.result?.deleted === true;
      setState(r, deleted ? 'removed' : 'mayRun');
      log('item ' + r.itemId + (deleted ? ' removed from the Codex queue' : ' not removed from the Codex queue: ' + String(JSON.stringify(res.error ?? res.result ?? res)).slice(0, 200)));
    }
  }

  // Names the drained lines in one TUI warning, as classify() counts them. A
  // line not yet judged may run on the old thread. A line the app-server showed
  // starting after the TUI left its thread (while the drain was taking it out,
  // after a delete it did not confirm, or while its queue/add reply was on its
  // way) ran out of sight: named as started. One that started while the TUI
  // was on its thread ran as usual: not named.
  function finishDrain(items, reason) {
    const removed = [], mayRun = [], ran = [];
    for (const r of items) {
      if (r.state === 'draining' || (r.thread && IN_QUEUE.has(r.state))) setState(r, 'mayRun');
      if (r.named) continue;
      const tags = classify(r);
      const list = tags.includes('startedLeft') ? ran : tags.includes('removed') ? removed : tags.includes('mayRun') ? mayRun : null;
      if (!list) continue;
      r.named = true;
      list.push(r);
    }
    const named = (rs) => rs.map((r) => r.itemId + ' on card ' + r.cardId).join(', ');
    let text = '';
    if (removed.length) text += '; not run, removed from the Codex queue: ' + named(removed);
    if (mayRun.length) text += '; may run on the old thread: ' + named(mayRun);
    if (ran.length) text += '; started on the old thread before it could be taken out: ' + named(ran);
    if (!text) return;
    log('queueing stopped (' + reason + ')' + text);
    warnTui('Hylla board items queued on the thread this terminal left (' + reason + ')' + text + '.'
      + [...removed, ...mayRun, ...ran].map((r) => ' ' + advice(r, { ifNotAcked: true })).join(''));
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
      warnTui('Hylla board items cannot reach this terminal: Codex refused its experimental queue (' + stats.queueRefused + ').' + lostText(all.filter((e) => !records.get(e.itemId)?.ran)));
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
    // From here an item/started with this client id on thread t is this line's.
    const rec = record(event, 'adding');
    rec.thread = t; rec.clientId = queueMessageId(token, event.itemId);
    log('queue/add for item ' + event.itemId);
    mine.done = request(c, 'thread/queue/add', { threadId: t, clientUserMessageId: rec.clientId, input: [{ type: 'text', text: lineOf(event), text_elements: [] }] }, queueReplyMs).then((r) => {
      if (sending !== mine) return;
      sending = null;
      if (r.timeout) {
        unknown(event, 'its queue/add got no reply in ' + queueReplyMs + ' ms', t);
        c.end('its queue/add got no reply');
      } else if (r.gone) {
        unknown(event, 'the relay\'s connection to the app-server ended while its queue/add was on its way', t);
      } else if (r.error) {
        // A line seen starting stays started: lose() and the classifier say so.
        const text = r.error.message ?? JSON.stringify(r.error);
        if (r.error.code === -32601 || NO_QUEUE.test(text)) queueRefused(text, [event]);
        else lose(event, 'Codex refused its queue/add: ' + String(text).slice(0, 200));
      } else if (typeof r.result?.queuedSubmission?.id !== 'string' || r.result.queuedSubmission.id === '') {
        unknown(event, 'its queue/add reply named no queued submission', t);
      } else {
        pendingIds.delete(event.itemId);
        addId(handledIds, event.itemId);
        rec.submissionId = r.result.queuedSubmission.id;
        setState(rec, 'queued');
        log('item ' + event.itemId + ' queued on thread ' + t + ' as ' + rec.submissionId + (rec.ran ? '; it had already started' : ''));
      }
      trim();
      pump();
    });
  }

  function offer(event) {
    if (!validEvent(event)) { log('invalid event dropped'); return 'invalid'; }
    if (!addressedTo(event.to, names)) { stats.wrongRecipient++; log('event ' + event.itemId + ' for ' + event.to.join(',') + ' dropped'); return 'wrong recipient'; }
    if (handledIds.has(event.itemId) || pendingIds.has(event.itemId) || unreadIds.has(event.itemId)) { stats.duplicates++; log('duplicate ' + event.itemId + ' dropped'); return 'duplicate'; }
    if (!verified(event)) { unread({ cardId: event.cardId, itemId: event.itemId, kind: event.kind, reason: String(event.unverified) }); return 'not read back'; }
    if (!boardId(event.cardId) || !boardId(event.itemId)) { lose(event, 'its ids hold characters a queued line may not carry'); return 'unsafe id'; }
    if (refused) { lose(event, 'queueing stopped: ' + stats.stopped); return 'refused'; }
    if (stats.queueRefused) { lose(event, 'the Codex queue was refused'); return 'queue refused'; }
    if (unsettled() >= maxRecords) { lose(event, 'the relay already holds the most unsettled lines it keeps (' + maxRecords + ')'); return 'full'; }
    addId(pendingIds, event.itemId);
    record(event, 'waiting');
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

  // A user message started on the bound thread, or on the thread the TUI left:
  // it is a line of the relay's only when its clientId is exactly that line's
  // clientUserMessageId, which holds this launch's random token. Its text
  // proves nothing. Whatever state the line is in (on its way, queued,
  // unknown, being deleted, or already judged lost, removed or one that may
  // run), noteStart() makes it started for good.
  function started(item, t) {
    if (item?.type !== 'userMessage' || typeof item.clientId !== 'string' || !item.clientId) return;
    for (const r of records.values()) if (r.clientId === item.clientId && r.thread === t) noteStart(r, t);
    trim();
  }

  // What the server sends the TUI, observed: the reply to its thread/start
  // binds, and a queued line's user message shows that it started.
  function fromServer(msg) {
    const on = msg.params?.threadId;
    if (msg.method === 'item/started' && typeof on === 'string' && (on === thread || on === leftThread)) return started(msg.params.item, on);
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

  // A connection on the event socket. Only one that began with the tee's hello
  // is the tee's: it alone may hand the relay items, unread and not-for-us
  // notices and acks. A line of another kind from any other connection is
  // dropped with no receipt.
  const TEE_LINES = new Set(['board_event', 'board_unread', 'board_skipped', 'board_acked']);
  // The lines each tee sent, by its pid and the line's seq: a tee sends a line
  // again on each new connection until a receipt names it, and a line seen
  // before is confirmed again but never judged or counted twice (an ack's
  // unreadable or mismatched receipt among them). At most maxIds are kept.
  const seenLines = new Set();
  function onEvents(sock) {
    eventConns.add(sock);
    let fromTee = false, lines = 0, pid = null;
    sock.on('error', () => {});
    sock.on('close', () => eventConns.delete(sock));
    createInterface({ input: sock, crlfDelay: Infinity }).on('line', (line) => {
      const first = ++lines === 1;
      let m; try { m = JSON.parse(line); } catch { log('a line on the event socket that is not JSON dropped'); return; }
      if (m?.type === 'tee_hello') {
        if (first && Number.isInteger(m.pid) && m.pid > 0) { fromTee = true; pid = m.pid; if (teePids.size < 64) teePids.add(m.pid); }
        else log('a tee hello that is not the first line of its connection, or names no pid, ignored');
        return;
      }
      if (TEE_LINES.has(m?.type) && !fromTee) {
        stats.rejectedLines++;
        log('a ' + m.type + ' line from an event socket connection that did not begin with the tee\'s hello rejected');
        return;
      }
      const key = TEE_LINES.has(m?.type) && Number.isInteger(m.seq) ? pid + ':' + m.seq : null;
      if (key !== null && seenLines.has(key)) {
        stats.resent++;
        log('a ' + m.type + ' line the tee sent again (seq ' + m.seq + ') confirmed again, not judged twice');
        sock.write(JSON.stringify({ type: 'received', seq: m.seq, itemId: m.event?.itemId ?? m.itemId }) + '\n');
        return;
      }
      if (key !== null) { seenLines.add(key); if (seenLines.size > maxIds) seenLines.delete(seenLines.values().next().value); }
      if (m?.type === 'board_event') offer(m.event);
      else if (m?.type === 'board_unread') unread(m);
      else if (m?.type === 'board_skipped') skipped(m);
      else if (m?.type === 'board_acked') acked(m);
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
    // The items whose line was queued and not taken out again, or seen
    // starting, that the relay has not seen acked: they may have run without an
    // ack, or not run yet. A line seen starting counts whatever became of its
    // queue/add or delete reply.
    notAcked: () => [...records.values()].filter(outstanding).map((r) => r.itemId),
    // What the relay holds about items, for a test or a person debugging it:
    // ids and states only.
    snapshot: () => ({ records: [...records.values()].map((r) => ({ ...r })), acked: [...ackedIds], handled: handledIds.size, pending: pendingIds.size, unread: unreadIds.size, notForUs: notForUsIds.size, waiting: waiting.map((e) => e.itemId), sending: sending?.event.itemId ?? null }),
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
      // Acks still held name an item never recorded: another item's.
      releaseHeld();
      // Lines the drain has not judged may run on the old thread.
      finishDrain([...records.values()], 'the relay closed');
      ctl?.end('the relay closed');
      tui?.destroy(); upstream?.destroy();
      for (const c of eventConns) c.destroy();
      tuiServer.close(); eventServer.close();
      for (const p of [tuiSocket, eventSocket]) rmSync(p, { force: true });
    },
  };
}

