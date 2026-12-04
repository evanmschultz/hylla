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
export async function decodeChannelEvent(note, names, call) {
  if (note?.method !== CHANNEL_METHOD) return { drop: 'not a channel event' };
  const mine = nameSet(names);
  if (!mine) return { drop: 'no recipient' };
  const shown = [...mine].join(',');
  const meta = note.params?.meta;
  if (!meta || !text(meta.kind) || !text(meta.card_id) || !text(meta.item_id) || typeof meta.to !== 'string') {
    return { drop: 'malformed meta' };
  }
  const metaTo = meta.to.split(',').map((s) => s.trim()).filter(Boolean);
  if (!addressedTo(metaTo, mine)) return { drop: 'addressed to ' + meta.to + ', none of ' + shown + ' (an alias missing from --alias?)', itemId: meta.item_id };
  let entry;
  if (meta.kind === 'card') {
    const card = await call('hylla_card_get', { card_id: meta.card_id });
    if (card?.card_id !== meta.card_id || card?.node_id !== meta.item_id) return { drop: 'card read does not match the event', itemId: meta.item_id };
    entry = { author: card.author, body: card.body, to: card.to ?? [], title: card.title };
  } else if (ENTRY_KINDS.has(meta.kind)) {
    const read = await call('hylla_board_entry_get', { entry_id: meta.item_id });
    const e = read?.entry;
    if (read?.card_id !== meta.card_id || e?.node_id !== meta.item_id) return { drop: 'entry read does not match the event', itemId: meta.item_id };
    entry = { author: e.author, body: e.body, to: e.to ?? [], title: e.title };
  } else {
    return { drop: 'unknown kind ' + meta.kind, itemId: meta.item_id };
  }
  if (!addressedTo(entry.to, mine)) return { drop: 'entry not addressed to any of ' + shown, itemId: meta.item_id };
  if (!text(entry.author) || typeof entry.body !== 'string') return { drop: 'entry has no author or text', itemId: meta.item_id };
  const event = { kind: meta.kind, cardId: meta.card_id, itemId: meta.item_id, author: entry.author, to: [...entry.to], text: entry.body };
  if (text(entry.title)) event.title = entry.title;
  for (const [k, name] of Object.entries(META_EXTRAS)) if (text(meta[k])) event[name] = meta[k];
  return { event };
}

export function validEvent(e) {
  return !!e && text(e.kind) && text(e.cardId) && text(e.itemId) && text(e.author) && typeof e.text === 'string'
    && Array.isArray(e.to) && e.to.every(text);
}

// The turn/start toolOutput that carries one event to the model. It is tool
// output, never user text.
export function eventToolOutput(e) {
  const board_event = { kind: e.kind, card_id: e.cardId, item_id: e.itemId, author: e.author, to: e.to, text: e.text };
  if (e.title) board_event.title = e.title;
  for (const k of ['action', 'questionId', 'answerId', 'followUpId']) if (e[k]) board_event[k] = e[k];
  return {
    name: EVENT_TOOL,
    output: JSON.stringify({
      board_event,
      after_reading: { tool: 'hylla_card_ack', card_key: e.cardId, item_id: e.itemId },
    }),
    retain: true,
  };
}

// The turn/start toolOutput that tells the model of items that did not reach
// it: the board hands an item to a session once, so the model must fetch it.
export function lossToolOutput(items) {
  return {
    name: EVENT_TOOL,
    output: JSON.stringify({
      board_items_not_delivered: items.map((i) => ({ card_id: i.cardId, item_id: i.itemId, reason: i.why })),
      what_to_do: 'These Hylla board items were addressed to you but did not reach you, and the board does not send them again. '
        + 'Read each with hylla_card_get (card_id, include_threads true), then ack it with hylla_card_ack (card_key = its card_id, item_id).',
    }),
    retain: true,
  };
}
