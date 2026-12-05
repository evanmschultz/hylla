// Turns one Hylla board channel notification into a board event for the relay.
// The display text of a notification is never trusted: the item is read back
// through the serve's own structured read, under the serve's own identity.

export const CHANNEL_METHOD = 'notifications/claude/channel';
export const EVENT_TOOL = 'hylla_board_event';

const ENTRY_KINDS = new Set(['comment', 'board_change', 'answer', 'question', 'follow_up']);
const META_EXTRAS = { action: 'action', question_id: 'questionId', answer_id: 'answerId', follow_up_id: 'followUpId' };

const text = (v) => typeof v === 'string' && v.length > 0;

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

// The turn/start toolOutput that carries one event to the model. It is tool
// output, never user text.
// How the model acks an item, with the first ack tool the session's filters let
// it call; null when they allow none.
function ackWith(cardId, itemId, canCall) {
  if (canCall('hylla_card_ack')) return { tool: 'hylla_card_ack', card_key: cardId, item_id: itemId };
  if (canCall('hylla_card_ack_batch')) return { tool: 'hylla_card_ack_batch', items: [{ card_key: cardId, item_id: itemId }] };
  return null;
}
const NO_ACK = 'This session cannot ack it: its tool filters turn hylla_card_ack and hylla_card_ack_batch off, so the item stays unacked.';
const NO_ACK_MANY = 'This session cannot ack them: its tool filters turn hylla_card_ack and hylla_card_ack_batch off, so they stay unacked.';

// What a person or the model can do about an item that may not have reached
// the model. It names only tools the session's filters let it call.
export function readAckAdvice(cardId, itemId, canCall = () => true, { ifNotAcked = false } = {}) {
  const read = canCall('hylla_card_get')
    ? 'Read it with hylla_card_get (card_id ' + cardId + ', include_threads true).'
    : 'This session cannot read it: its tool filters turn hylla_card_get off; open card ' + cardId + ' in the Hylla app to read it.';
  const ack = ackWith(cardId, itemId, canCall);
  if (!ack) return read + ' ' + NO_ACK;
  const how = ack.tool === 'hylla_card_ack' ? 'hylla_card_ack (card_key ' + cardId + ', item_id ' + itemId + ')' : 'hylla_card_ack_batch (items [{card_key ' + cardId + ', item_id ' + itemId + '}])';
  return read + ' Then ack it with ' + how + (ifNotAcked ? ' if it is not acked yet.' : '.');
}

export function eventToolOutput(e, canCall = () => true) {
  const board_event = { kind: e.kind, card_id: e.cardId, item_id: e.itemId, author: e.author, to: e.to, text: e.text };
  if (e.title) board_event.title = e.title;
  for (const k of ['action', 'questionId', 'answerId', 'followUpId']) if (e[k]) board_event[k] = e[k];
  // Display text the serve's own read did not confirm.
  if (typeof e.unverified === 'string' && e.unverified) board_event.unverified = e.unverified;
  return {
    name: EVENT_TOOL,
    output: JSON.stringify({
      board_event,
      after_reading: ackWith(e.cardId, e.itemId, canCall) ?? { no_ack: NO_ACK },
    }),
    retain: true,
  };
}

// The turn/start toolOutput that tells the model of items that did not reach
// it: the board hands an item to a session once, so the model must fetch it.
export function lossToolOutput(items, canCall = () => true) {
  const read = canCall('hylla_card_get') ? 'Read each with hylla_card_get (card_id, include_threads true)' : 'You cannot read them here: the session\'s tool filters turn hylla_card_get off, so tell the person to open each card in the Hylla app';
  const ack = ackWith('', '', canCall);
  const then = !ack ? '. ' + NO_ACK_MANY
    : ack.tool === 'hylla_card_ack' ? ', then ack it with hylla_card_ack (card_key = its card_id, item_id).'
    : ', then ack them with hylla_card_ack_batch (items: each card_key = its card_id, item_id).';
  return {
    name: EVENT_TOOL,
    output: JSON.stringify({
      board_items_not_delivered: items.map((i) => ({ card_id: i.cardId, item_id: i.itemId, reason: i.why })),
      what_to_do: 'These Hylla board items were addressed to you but did not reach you, and the board does not send them again. ' + read + then,
    }),
    retain: true,
  };
}
