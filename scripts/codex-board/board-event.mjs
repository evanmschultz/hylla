// Turns one Hylla board channel notification into a board event for the relay,
// and writes the fixed line the relay queues for it.
// The display text of a notification is never trusted: the item is read back
// through the serve's own structured read, under the serve's own identity.

export const CHANNEL_METHOD = 'notifications/claude/channel';

const ENTRY_KINDS = new Set(['comment', 'board_change', 'answer', 'question', 'follow_up']);
const META_EXTRAS = { action: 'action', question_id: 'questionId', answer_id: 'answerId', follow_up_id: 'followUpId' };

const text = (v) => typeof v === 'string' && v.length > 0;

// Control and bidi characters (a newline or an escape in an id, say) shown as
// '?' wherever a person reads ids: a TUI warning, the launcher's final line.
const UNPRINTABLE = /[\x00-\x1f\x7f-\x9f\u{061c}\u{200b}-\u{200f}\u{2028}\u{2029}\u{202a}-\u{202e}\u{2060}-\u{2069}\u{feff}]/gu;
export const printable = (s) => String(s).replace(UNPRINTABLE, '?');

// The names one session goes by: its board name and each alias of it.
export function nameSet(names) {
  const list = (Array.isArray(names) ? names : [names]).filter(text);
  return list.length ? new Set(list) : null;
}

// True when `to` names any of the session's names.
export const addressedTo = (to, names) => Array.isArray(to) && to.some((n) => names.has(n));

// call(tool, args) resolves the tool's structured result or throws.
// `names` is the session's board name and its aliases: the serve routes an
// item to the session under any of them, and writes the item's own `to`.
// canCall(tool) says whether the session's tool filters let that tool run; a
// read the filters forbid is never made, and the event then carries only what
// the notification says, marked unverified.
// A drop with notForUs set is an item the session is not a recipient of, and
// `to` the names it is addressed to: it is never reported as one to read.
export async function decodeChannelEvent(note, names, call, { canCall = () => true } = {}) {
  if (note?.method !== CHANNEL_METHOD) return { drop: 'not a channel event' };
  const mine = nameSet(names);
  if (!mine) return { drop: 'no recipient' };
  const shown = [...mine].join(',');
  const meta = note.params?.meta;
  if (!meta || !text(meta.kind) || !text(meta.card_id) || !text(meta.item_id) || typeof meta.to !== 'string') {
    return { drop: 'malformed meta' };
  }
  const metaTo = meta.to.split(',').map((s) => s.trim()).filter(Boolean);
  if (!addressedTo(metaTo, mine)) return { drop: 'addressed to ' + meta.to + ', none of ' + shown + ' (an alias missing from --alias?)', itemId: meta.item_id, notForUs: true, to: metaTo };
  const tool = meta.kind === 'card' ? 'hylla_card_get' : ENTRY_KINDS.has(meta.kind) ? 'hylla_board_entry_get' : null;
  if (!tool) return { drop: 'unknown kind ' + meta.kind, itemId: meta.item_id };
  if (!canCall(tool)) {
    const event = { kind: meta.kind, cardId: meta.card_id, itemId: meta.item_id, author: text(meta.author) ? meta.author : 'unknown (not read back)', to: metaTo, text: typeof note.params.content === 'string' ? note.params.content : '', unverified: tool + ' is off in this session\'s tool filters' };
    for (const [k, name] of Object.entries(META_EXTRAS)) if (text(meta[k])) event[name] = meta[k];
    return { event };
  }
  let entry;
  if (meta.kind === 'card') {
    const card = await call('hylla_card_get', { card_id: meta.card_id });
    if (card?.card_id !== meta.card_id || card?.node_id !== meta.item_id) return { drop: 'card read does not match the event', itemId: meta.item_id };
    entry = { author: card.author, body: card.body, to: card.to ?? [], title: card.title };
  } else {
    const read = await call('hylla_board_entry_get', { entry_id: meta.item_id });
    const e = read?.entry;
    if (read?.card_id !== meta.card_id || e?.node_id !== meta.item_id) return { drop: 'entry read does not match the event', itemId: meta.item_id };
    entry = { author: e.author, body: e.body, to: e.to ?? [], title: e.title };
  }
  if (!addressedTo(entry.to, mine)) return { drop: 'entry not addressed to any of ' + shown, itemId: meta.item_id, notForUs: true, to: Array.isArray(entry.to) ? entry.to.filter(text) : [] };
  if (!text(entry.author) || typeof entry.body !== 'string') return { drop: 'entry has no author or text', itemId: meta.item_id };
  const event = { kind: meta.kind, cardId: meta.card_id, itemId: meta.item_id, author: entry.author, to: [...entry.to], text: entry.body };
  if (text(entry.title)) event.title = entry.title;
  for (const [k, name] of Object.entries(META_EXTRAS)) if (text(meta[k])) event[name] = meta[k];
  return { event };
}

// Codex's tool filters: enabled_tools, when set, lists the tools that run;
// disabled_tools then removes some.
export function toolFilter(enabled, disabled) {
  return (name) => (!Array.isArray(enabled) || enabled.includes(name)) && !(Array.isArray(disabled) && disabled.includes(name));
}

export function validEvent(e) {
  return !!e && text(e.kind) && text(e.cardId) && text(e.itemId) && text(e.author) && typeof e.text === 'string'
    && Array.isArray(e.to) && e.to.every(text);
}

// An item is verified when the serve's own structured read confirmed its card
// id, item id, contents and that its `to` names this session. Only a verified
// item gets ack advice: for any other, the event and every recovery text offer
// discovery only, and never say it was addressed to this session.
// Any unverified value other than absent, null, false or the empty string makes it unverified.
export const verified = (e) => !!e && (e.unverified === undefined || e.unverified === null || e.unverified === false || e.unverified === '');

// The author a board batch ack names: the session's board name.
const batchAuthor = (author) => (text(author) ? author : '<your board name>');

// The serve lets only an orch call hylla_board_batch, whatever the session's
// tool filters say: it is named as an ack route only after the dedicated
// tools, and only with this condition.
const BATCH_IF = 'if this session may use hylla_board_batch (the dedicated ack tools are off here, and the serve lets only an orch call it)';

// How the model acks a verified item, with the first ack tool the session's
// filters let it call; null when they allow none. hylla_board_batch requires
// an author: the session's board name.
export function ackWith(cardId, itemId, canCall, author) {
  if (canCall('hylla_card_ack')) return { tool: 'hylla_card_ack', card_key: cardId, item_id: itemId };
  if (canCall('hylla_card_ack_batch')) return { tool: 'hylla_card_ack_batch', items: [{ card_key: cardId, item_id: itemId }] };
  if (canCall('hylla_board_batch')) return { tool: 'hylla_board_batch', author: batchAuthor(author), items: [{ op: 'ack', card_key: cardId, item_id: itemId }], only_if: BATCH_IF };
  return null;
}
const ACK_TOOLS = 'hylla_card_ack, hylla_card_ack_batch and hylla_board_batch';
const NO_ACK = 'This session cannot ack it: its tool filters turn ' + ACK_TOOLS + ' off, so the item stays unacked.';
const ackText = (ack, cardId, itemId) => ack.tool === 'hylla_card_ack' ? 'hylla_card_ack (card_key ' + cardId + ', item_id ' + itemId + ')'
  : ack.tool === 'hylla_card_ack_batch' ? 'hylla_card_ack_batch (items [{card_key ' + cardId + ', item_id ' + itemId + '}])'
  : 'hylla_board_batch (author ' + ack.author + ', items [{op ack, card_key ' + cardId + ', item_id ' + itemId + '}])';

// An item read by its own id with hylla_board_entry_get: any kind but a card.
const entryRead = (kind, canCall) => ENTRY_KINDS.has(kind) && !canCall('hylla_card_get') && canCall('hylla_board_entry_get');

// How to find an item: never an ack, never a claim of its recipient.
export function discoveryAdvice(cardId, itemId, canCall = () => true, kind) {
  if (canCall('hylla_card_get')) return 'To find it, read card ' + cardId + ' with hylla_card_get (card_id ' + cardId + ', include_threads true) and look for item ' + itemId + '.';
  if (entryRead(kind, canCall)) return 'To find it, read item ' + itemId + ' with hylla_board_entry_get (entry_id ' + itemId + '); it is on card ' + cardId + '.';
  return 'To find it, open card ' + cardId + ' in the Hylla app and look for item ' + itemId + ' (hylla_card_get is off in this session\'s tool filters).';
}

// What a person or the model can do about an item that may not have reached
// the model. It names only tools the session's filters let it call, and an
// ack only for a verified item. A verified entry (any kind but a card) can be
// read by its id with hylla_board_entry_get when hylla_card_get is off.
export function readAckAdvice(cardId, itemId, canCall = () => true, { ifNotAcked = false, verified: isVerified = false, author, kind } = {}) {
  if (!isVerified) return discoveryAdvice(cardId, itemId, canCall, kind) + ' It was not read back, so this session does not know that it is addressed here; nothing here asks to ack it.';
  const read = canCall('hylla_card_get')
    ? 'Read it with hylla_card_get (card_id ' + cardId + ', include_threads true).'
    : entryRead(kind, canCall)
      ? 'Read it with hylla_board_entry_get (entry_id ' + itemId + '); it is on card ' + cardId + '.'
      : 'This session cannot read it: its tool filters turn hylla_card_get off; open card ' + cardId + ' in the Hylla app to read it.';
  const ack = ackWith(cardId, itemId, canCall, author);
  if (!ack) return read + ' ' + NO_ACK;
  const then = ack.only_if ? ' Then, ' + ack.only_if + ', ack it with ' : ' Then ack it with ';
  return read + then + ackText(ack, cardId, itemId) + (ifNotAcked ? ' if it is not acked yet.' : '.');
}

// An id a queued line may carry: a card key or an item id, never free text.
export const safeId = (v) => typeof v === 'string' && /^[A-Za-z0-9][A-Za-z0-9._:-]{0,199}$/.test(v);

// The first words of every queued line: it says that a program wrote it, not
// the person.
export const QUEUE_LINE_START = 'Automated notice from the Hylla board add-on (not typed by the person): a Hylla board item is waiting: ';

// The one line Hylla queues on the Codex thread for a verified item. It holds
// ids, names and tool names only, never the item's text, title or author: the
// model reads the item itself, through the board server, as tool output, and
// acks it only when that read names this session as a recipient. It names only
// tools the session's filters let the model call. names: the session's board
// name and aliases; a name a line may not carry is left out.
export function queueLine(cardId, itemId, canCall = () => true, { kind, author, names } = {}) {
  if (!safeId(cardId) || !safeId(itemId)) throw new Error('a queued line carries only plain ids');
  const shown = (Array.isArray(names) ? names : names instanceof Set ? [...names] : [author]).filter(safeId);
  const to = shown.length ? shown.join(' or ') : 'this session\'s board name';
  const readTool = canCall('hylla_card_get') ? 'hylla_card_get (card_id ' + cardId + ', include_threads true)'
    : entryRead(kind, canCall) ? 'hylla_board_entry_get (entry_id ' + itemId + ')' : null;
  const read = readTool ? 'Read it with ' + readTool
    : 'Ask the person to open card ' + cardId + ' in the Hylla app to read it (this session cannot read it: its tool filters turn hylla_card_get off)';
  const ack = ackWith(cardId, itemId, canCall, safeId(author) ? author : undefined);
  const shows = readTool ? 'the read shows' : 'the person confirms';
  const then = !ack ? '. It cannot be acknowledged here: this session\'s tool filters turn ' + ACK_TOOLS + ' off.'
    : '; acknowledge it with ' + ackText(ack, cardId, itemId) + ' only if ' + shows + ' it is addressed to ' + to + (ack.only_if ? ', and only ' + ack.only_if : '') + '.';
  return QUEUE_LINE_START + 'card ' + cardId + ', item ' + itemId + '. ' + read + then;
}

// The clientUserMessageId of an item's queued line: the relay's random token
// for this launch, then the item id. A client that does not hold the token
// cannot make it from the item id, so a user message that starts with it is
// the relay's own line. The stock queue does not refuse a second id like it;
// the relay sends each item once.
export const queueMessageId = (token, itemId) => 'hylla-board-' + token + '-' + itemId;

// Item ids for the final line, each with its card when `cards` (item id to
// card id) knows it: the card is what hylla_card_get and the acks need.
export function namedItems(ids, cards = {}) {
  return ids.map((id) => (Object.hasOwn(cards, id) ? id + ' on card ' + cards[id] : id)).join(', ');
}

// The launcher's advice for items that may not have reached the model:
// discovery for each, and an ack only for those named in `ackable`.
export function finalAdvice(canCall = () => true, ackable = [], { author, cards } = {}) {
  const read = canCall('hylla_card_get') ? 'find each by reading its card with hylla_card_get'
    : canCall('hylla_board_entry_get') ? 'find each board entry (any kind but a card) by reading it with hylla_board_entry_get (entry_id: its item id), and each card by opening it in the Hylla app (hylla_card_get is off in this session)'
    : 'find each by opening its card in the Hylla app (hylla_card_get is off in this session)';
  if (!ackable.length) return read;
  const batch = !canCall('hylla_card_ack') && !canCall('hylla_card_ack_batch') && canCall('hylla_board_batch');
  const ack = canCall('hylla_card_ack') ? 'hylla_card_ack' : canCall('hylla_card_ack_batch') ? 'hylla_card_ack_batch' : batch ? 'hylla_board_batch (an ack item, author ' + batchAuthor(author) + ')' : null;
  return read + '; ' + namedItems(ackable, cards) + (ackable.length === 1 ? ' was' : ' were') + ' read back as addressed to this session: '
    + (ack ? 'ack ' + (ackable.length === 1 ? 'it' : 'each') + ' with ' + ack + (batch ? ' ' + BATCH_IF + ', and' : '') + ' if it is not acked' : 'this session cannot ack ' + (ackable.length === 1 ? 'it' : 'them') + ' (its ack tools are off)');
}

// The ids of report groups ({ count, ids }) the relay did not count, each with
// its card when known, and how many the reports counted but did not name.
function uncounted(ackedIds, groups, cards) {
  const counted = new Set(ackedIds);
  const ids = [...new Set(groups.flatMap((g) => g.ids))].filter((id) => !counted.has(id));
  const unlisted = groups.reduce((n, g) => n + Math.max(0, g.count - g.ids.length), 0);
  if (!ids.length && !unlisted) return '';
  return namedItems(ids, cards) + (unlisted ? (ids.length ? ', ' : '') + unlisted + ' more unnamed' : '');
}

// The final line's part on acks the tee told the relay of without a receipt:
// the relay may or may not have counted them. An id the relay counted (all
// of this session's, not a capped list) is not listed again.
export function ackConfirmationUnknown(ackedIds, groups, cards = {}) {
  const named = uncounted(ackedIds, groups, cards);
  return named ? '; ack confirmation unknown (' + named + ')' : '';
}

// The final line's part on acks the tee dropped while the relay was away: they
// were never sent to it, so they are not counted.
export function ackNotSent(ackedIds, groups, cards = {}) {
  const named = uncounted(ackedIds, groups, cards);
  return named ? '; ack(s) not sent to the relay, so not counted (' + named + ')' : '';
}
