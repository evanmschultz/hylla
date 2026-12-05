#!/usr/bin/env node
// A stand-in for `hylla serve --board-channel <name>` in relay.test.mjs: a
// stdio MCP server that emits board channel notifications on command and
// answers the structured reads from a fixture table. Commands arrive as JSON
// lines on the control socket: {"entries": {...}}, {"cards": {...}}, {"emit": params},
// {"hold": [ids]} (reads of these, and acks of these item ids, get no reply), {"calls": true}, {"pid": true},
// {"env": name}, {"cwd": true}, {"argv": true}, {"sayAndExit": message}, {"release": [ids]} (held reads of these
// are answered now) or {"answerHeldAndExit": true} (every held read is answered,
// then the serve exits at once). With --ignore-eof it keeps running
// after its input ends, as a stuck serve would; with --ignore-term it ignores SIGTERM.
// hylla_board_batch answers each item as landed, and hylla_card_ack_batch each
// item with a receipt, as the real serve does; {"replies": {tool: result}} makes
// a tool answer with that structured result instead.

import net from 'node:net';
import { createInterface } from 'node:readline';

const control = process.argv[process.argv.indexOf('--control') + 1];
const ignoreEof = process.argv.includes('--ignore-eof');
if (process.argv.includes('--ignore-term')) process.on('SIGTERM', () => {});
const ACKS = new Set(['hylla_card_ack', 'hylla_card_ack_batch']);
let entries = {}, cards = {}, hold = new Set(), replies = {};
const calls = [];
const held = [];
function answer(id, name, a) {
  if (name in replies) return result(id, replies[name]);
  if (name === 'hylla_card_ack_batch') return result(id, { items: a.items.map((i, n) => ({ card_id: i.card_key, item_id: i.item_id, recipient: 'fake', receipt_id: 'r-' + n, at: 0, written: true })) });
  if (ACKS.has(name)) return result(id, { card_id: a.card_key, item_id: a.item_id, recipient: 'fake', receipt_id: 'r-0', at: 0, written: true });
  const found = name === 'hylla_board_entry_get' ? entries[a.entry_id] : name === 'hylla_card_get' ? cards[a.card_id] : undefined;
  if (found) result(id, found);
  else send({ id, result: { isError: true, content: [{ type: 'text', text: 'not found' }] } });
}
const send = (m) => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', ...m }) + '\n');
const result = (id, value) => send({ id, result: { content: [{ type: 'text', text: JSON.stringify(value) }], structuredContent: value } });

createInterface({ input: process.stdin, crlfDelay: Infinity }).on('line', (line) => {
  const m = JSON.parse(line);
  if (m.id === undefined) return;
  if (m.method === 'initialize') {
    send({ id: m.id, result: { protocolVersion: m.params?.protocolVersion ?? '2025-06-18', capabilities: { tools: {}, experimental: { 'claude/channel': {} } }, serverInfo: { name: 'fake-hylla', version: '0.0.0' } } });
  } else if (m.method === 'tools/list') {
    const tool = (name, prop) => ({ name, description: name, inputSchema: { type: 'object', properties: { [prop]: { type: 'string' } }, required: [prop] } });
    send({ id: m.id, result: { tools: [tool('hylla_board_entry_get', 'entry_id'), tool('hylla_card_get', 'card_id')] } });
  } else if (m.method === 'tools/call') {
    const { name, arguments: a } = m.params;
    calls.push({ id: m.id, name, a });
    if (name === 'hylla_board_batch') return result(m.id, name in replies ? replies[name] : { items: a.items.map((it, index) => ({ index, tool: 'hylla_card_' + it.op, status: 'landed' })) });
    if (hold.has(a.entry_id ?? a.card_id ?? a.item_id)) { held.push({ id: m.id, name, a }); return; }
    answer(m.id, name, a);
  } else if (m.method === 'ping') {
    send({ id: m.id, result: {} });
  } else {
    send({ id: m.id, error: { code: -32601, message: 'method not found' } });
  }
});

const server = net.createServer((sock) => {
  createInterface({ input: sock, crlfDelay: Infinity }).on('line', (line) => {
    const c = JSON.parse(line);
    if (c.entries) entries = { ...entries, ...c.entries };
    if (c.cards) cards = { ...cards, ...c.cards };
    if (c.emit) send({ method: 'notifications/claude/channel', params: c.emit });
    if (c.hold) hold = new Set([...hold, ...c.hold]);
    if (c.replies) replies = { ...replies, ...c.replies };
    if (c.sayAndExit) { sock.write('{"ok":true}\n'); process.stdout.write(JSON.stringify({ jsonrpc: '2.0', ...c.sayAndExit }) + '\n', () => process.exit(3)); return; }
    if (c.release) for (const h of held.splice(0)) { if (c.release.includes(h.a.entry_id ?? h.a.card_id ?? h.a.item_id)) answer(h.id, h.name, h.a); else held.push(h); }
    if (c.answerHeldAndExit) {
      sock.write('{"ok":true}\n');
      const last = held.splice(0).map((h) => { const f = h.name === 'hylla_board_entry_get' ? entries[h.a.entry_id] : cards[h.a.card_id]; return JSON.stringify({ jsonrpc: '2.0', id: h.id, result: { content: [{ type: 'text', text: JSON.stringify(f) }], structuredContent: f } }) + '\n'; }).join('');
      process.stdout.write(last, () => process.exit(3));
      return;
    }
    if (c.calls) { sock.write(JSON.stringify(calls) + '\n'); return; }
    if (c.pid) { sock.write(JSON.stringify({ pid: process.pid }) + '\n'); return; }
    if (c.env) { sock.write(JSON.stringify({ value: process.env[c.env] ?? null }) + '\n'); return; }
    if (c.cwd) { sock.write(JSON.stringify({ cwd: process.cwd() }) + '\n'); return; }
    if (c.argv) { sock.write(JSON.stringify({ argv: process.argv.slice(2) }) + '\n'); return; }
    sock.write('{"ok":true}\n');
  });
});
server.listen(control);
process.stdin.on('end', () => { if (ignoreEof) return; server.close(); process.exit(0); });
process.on('exit', () => { try { server.close(); } catch {} });
