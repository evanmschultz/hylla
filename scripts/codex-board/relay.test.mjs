// node --test scripts/codex-board/relay.test.mjs
// A stock `codex app-server` on a unix socket, a local fixture model, the
// relay, and the mcp-tee wrapping a fake Hylla serve. No real account, no real
// board: HOME and CODEX_HOME are a private folder the test removes.

import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { spawn } from 'node:child_process';
import { mkdtempSync, mkdirSync, realpathSync, rmSync, existsSync, writeFileSync, readdirSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';
import { fileURLToPath } from 'node:url';
import net from 'node:net';
import { startRelay, FrameReader, encodeFrame, acceptKey } from './relay.mjs';
import { decodeChannelEvent } from './board-event.mjs';
import { execFileSync } from 'node:child_process';

const HERE = fileURLToPath(new URL('.', import.meta.url));
const CODEX = process.env.CODEX_BIN ?? '/opt/homebrew/bin/codex';
const RECIPIENT = 'fixture';
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function waitFor(fn, ms, what) {
  const end = Date.now() + ms;
  for (;;) {
    const v = await fn();
    if (v) return v;
    if (Date.now() > end) throw new Error('timed out waiting for ' + what);
    await sleep(50);
  }
}

// The fixture model: one reply per request, slow enough that overlapping
// turns would show; it echoes the item id of a board event it was given.
async function startModel() {
  const requests = [];
  let inFlight = 0, maxInFlight = 0, n = 0;
  const server = createServer(async (req, res) => {
    inFlight++; maxInFlight = Math.max(maxInFlight, inFlight);
    try {
      let body = '';
      for await (const c of req) body += c;
      const input = JSON.parse(body).input;
      const last = input.at(-1);
      const rec = { last, inputs: input, started: Date.now() };
      requests.push(rec);
      let reply = 'OK';
      if (last?.type === 'function_call_output') reply = 'RELAYED ' + (JSON.parse(last.output).board_event?.item_id ?? 'notice');
      await sleep(300);
      const id = 'resp_' + (++n), msg = { id: 'msg_' + n, type: 'message', status: 'completed', role: 'assistant', content: [{ type: 'output_text', text: reply, annotations: [] }] };
      res.writeHead(200, { 'Content-Type': 'text/event-stream' });
      const ev = (type, f) => res.write('event: ' + type + '\ndata: ' + JSON.stringify({ type, ...f }) + '\n\n');
      ev('response.created', { response: { id, status: 'in_progress', output: [] } });
      ev('response.output_item.added', { output_index: 0, item: { ...msg, status: 'in_progress', content: [] } });
      ev('response.output_text.delta', { item_id: msg.id, output_index: 0, content_index: 0, delta: reply });
      ev('response.output_item.done', { output_index: 0, item: msg });
      ev('response.completed', { response: { id, status: 'completed', output: [msg] } });
      res.end();
      rec.ended = Date.now();
    } finally { inFlight--; }
  });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  return { requests, port: server.address().port, max: () => maxInFlight, close: () => { server.closeAllConnections(); return new Promise((r) => server.close(r)); } };
}

const modelConfig = (port) => ({
  model: 'fixture', model_provider: 'fixture', 'model_providers.fixture.name': 'fixture',
  'model_providers.fixture.base_url': 'http://127.0.0.1:' + port + '/v1', 'model_providers.fixture.wire_api': 'responses',
  'model_providers.fixture.supports_websockets': false, 'analytics.enabled': false, 'feedback.enabled': false, check_for_update_on_startup: false,
});
const flags = (cfg) => Object.entries(cfg).flatMap(([k, v]) => ['-c', k + '=' + JSON.stringify(v)]);

async function setup({ lossNotices = true } = {}) {
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'cxb-t-')));
  const home = join(root, 'home');
  mkdirSync(home);
  const paths = { root, home, as: join(root, 'as.sock'), tui: join(root, 'tui.sock'), ev: join(root, 'ev.sock'), ctl: join(root, 'ctl.sock') };
  const model = await startModel();
  const logs = [];
  const relay = await startRelay({ tuiSocket: paths.tui, upstreamSocket: paths.as, eventSocket: paths.ev, recipient: RECIPIENT, log: (s) => logs.push(s), lossNotices });
  const cfg = {
    ...modelConfig(model.port),
    'mcp_servers.hylla_board.command': process.execPath,
    'mcp_servers.hylla_board.args': [join(HERE, 'mcp-tee.mjs'), '--relay', paths.ev, '--recipient', RECIPIENT, '--', process.execPath, join(HERE, 'fixtures/fake-hylla-serve.mjs'), '--control', paths.ctl],
  };
  const env = { HOME: home, CODEX_HOME: home, TMPDIR: root + '/', PATH: '/opt/homebrew/bin:/usr/bin:/bin' };
  const server = spawn(CODEX, ['app-server', '--listen', 'unix://' + paths.as, ...flags(cfg)], { cwd: root, env, stdio: ['ignore', 'pipe', 'pipe'] });
  let serverLog = '';
  server.stdout.on('data', (s) => { serverLog = (serverLog + s).slice(-8000); });
  server.stderr.on('data', (s) => { serverLog = (serverLog + s).slice(-8000); });
  const serverClosed = new Promise((r) => server.on('close', r));
  await waitFor(() => new Promise((r) => { const s = net.connect(paths.as); s.on('connect', () => { s.destroy(); r(true); }); s.on('error', () => r(false)); }), 20000, 'app-server socket; log: ' + serverLog);
  const cleanup = async () => {
    relay.close();
    if (server.exitCode === null && server.signalCode === null) server.kill('SIGTERM');
    await Promise.race([serverClosed, sleep(5000)]);
    if (server.exitCode === null && server.signalCode === null) { server.kill('SIGKILL'); await serverClosed; }
    await model.close();
    rmSync(root, { recursive: true, force: true });
  };
  return { paths, model, relay, logs, env, cfg, serverLog: () => serverLog, cleanup };
}

// A client that speaks to the relay as the Codex TUI does.
function tuiClient(path) {
  return new Promise((resolve, reject) => {
    const sock = net.connect(path);
    const seen = [], pending = new Map();
    let n = 0, head = Buffer.alloc(0), upgraded = false, parts = [];
    const reader = new FrameReader((f) => {
      if (f.op >= 8) return;
      parts.push(f.payload);
      if (!f.fin) return;
      const m = JSON.parse(Buffer.concat(parts).toString('utf8'));
      parts = [];
      seen.push(m);
      if (m.method === undefined && pending.has(m.id)) { const cb = pending.get(m.id); pending.delete(m.id); cb(m); }
    });
    sock.on('error', reject);
    sock.on('connect', () => sock.write('GET /rpc HTTP/1.1\r\nHost: localhost\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: ' + randomBytes(16).toString('base64') + '\r\nx-codex-app-server-compression: zstd-stream-v1\r\n\r\n'));
    sock.on('data', (c) => {
      if (upgraded) return reader.push(c);
      head = Buffer.concat([head, c]);
      const end = head.indexOf('\r\n\r\n');
      if (end < 0) return;
      const status = head.subarray(0, end).toString();
      if (!status.startsWith('HTTP/1.1 101')) return reject(new Error(status));
      upgraded = true;
      const rest = head.subarray(end + 4);
      if (rest.length) reader.push(rest);
      const send = (m) => sock.write(encodeFrame(JSON.stringify(m), true));
      resolve({
        seen, send, raw: (b) => sock.write(b), close: () => sock.destroy(),
        request(method, params, id = 'tui-' + (++n)) {
          return new Promise((res, rej) => { pending.set(id, (m) => (m.error ? rej(new Error(JSON.stringify(m.error))) : res(m.result))); send({ id, method, params }); });
        },
      });
    });
  });
}

const control = (path, cmd) => new Promise((resolve, reject) => {
  const s = net.connect(path);
  let buf = '';
  s.on('error', reject);
  s.on('connect', () => s.write(JSON.stringify(cmd) + '\n'));
  s.on('data', (c) => { buf += c; if (buf.includes('\n')) { s.end(); resolve(JSON.parse(buf)); } });
});

const note = (kind, card_id, item_id, to, extra = {}) => ({ content: 'display text only', meta: { kind, card_id, item_id, to, ...extra } });
const boardEvents = (model) => model.requests.filter((r) => r.last?.type === 'function_call_output').map((r) => ({ name: r.last.name, ...JSON.parse(r.last.output) }));
const turnsOn = (client, method) => client.seen.filter((m) => m.method === method);

test('addressed board events start one turn each on the TUI thread, through the relay', { timeout: 120000 }, async () => {
  // This case counts turns; loss notices have their own cases.
  const t = await setup({ lossNotices: false });
  try {
    const client = await tuiClient(t.paths.tui);
    await client.request('initialize', { clientInfo: { name: 'codex-tui', title: null, version: '0.173.0' }, capabilities: { experimentalApi: true } }, 'initialize');
    client.send({ method: 'initialized' });

    // Before binding: an event reaches the relay, and no turn starts.
    const early = { kind: 'comment', cardId: 'card-0', itemId: 'item-0', author: 'Fixture Zero', to: [RECIPIENT], text: 'Sent before the TUI had a thread.' };
    const evSock = net.connect(t.paths.ev);
    await new Promise((r) => evSock.on('connect', r));
    evSock.write(JSON.stringify({ type: 'board_event', event: early }) + '\n');
    await sleep(1500);
    assert.equal(t.model.requests.length, 0, 'no model request before binding');
    assert.equal(turnsOn(client, 'turn/started').length, 0, 'no turn before binding');
    assert.equal(t.relay.stats.bound, false);

    // The TUI's own thread/start binds the relay.
    const started = await client.request('thread/start', { cwd: t.paths.root, model: 'fixture', modelProvider: 'fixture', sandbox: 'read-only', approvalPolicy: 'never', ephemeral: true }, 'startup-thread-start-1');
    const thread = started.thread.id;
    assert.equal(t.relay.stats.threadId, thread);

    // The held event goes once the thread is idle.
    await waitFor(() => turnsOn(client, 'turn/completed').length >= 1, 30000, 'the held event turn; ' + t.logs.join(' | '));
    assert.deepEqual(boardEvents(t.model).map((e) => e.board_event.item_id), ['item-0']);

    await waitFor(() => existsSync(t.paths.ctl), 30000, 'the fake serve control socket; ' + t.serverLog());
    const entries = {
      'item-A': { card_id: 'card-A', card_node_id: 'n-A', entry: { node_id: 'item-A', kind: 'comment', author: 'Fixture Alpha', body: 'First line.\nSecond line.', to: [RECIPIENT] } },
      'item-B': { card_id: 'card-B', card_node_id: 'n-B', entry: { node_id: 'item-B', kind: 'question', author: 'Fixture Beta', body: 'Literal: "two"; λ.', title: 'Which one?', to: ['other', RECIPIENT] } },
      'item-W': { card_id: 'card-W', card_node_id: 'n-W', entry: { node_id: 'item-W', kind: 'comment', author: 'Fixture Wrong', body: 'not for you', to: ['other'] } },
      'item-M': { card_id: 'card-M', card_node_id: 'n-M', entry: { node_id: 'item-M', kind: 'comment', author: 'Fixture Mismatch', body: 'entry says other', to: ['other'] } },
    };
    const cards = { 'card-C': { card_id: 'card-C', node_id: 'item-C', author: 'Fixture Gamma', body: 'A new card for you.', title: 'Card C', to: [RECIPIENT] } };
    await control(t.paths.ctl, { entries, cards });

    // The TUI starts its own turn; events that arrive meanwhile wait for it.
    const own = client.request('turn/start', { threadId: thread, input: [{ type: 'text', text: 'a turn the person typed' }] });
    await sleep(50);
    for (const emit of [
      note('comment', 'card-A', 'item-A', RECIPIENT),
      note('comment', 'card-A', 'item-A', RECIPIENT),
      note('comment', 'card-W', 'item-W', 'other'),
      note('comment', 'card-M', 'item-M', RECIPIENT),
      note('comment', 'card-X', 'item-A', RECIPIENT),
      note('question', 'card-B', 'item-B', 'other,' + RECIPIENT, { question_id: 'item-B' }),
      note('card', 'card-C', 'item-C', RECIPIENT),
    ]) await control(t.paths.ctl, { emit });
    // A wrong recipient that reaches the relay directly is dropped there too.
    evSock.write(JSON.stringify({ type: 'board_event', event: { ...early, itemId: 'item-Z', to: ['other'] } }) + '\n');
    await own;

    await waitFor(() => turnsOn(client, 'turn/completed').length >= 5, 60000, 'five turns; ' + t.logs.join(' | '));
    await sleep(2000);

    assert.equal(turnsOn(client, 'turn/completed').length, 5, 'exactly five turns');
    assert.equal(t.model.requests.length, 5, 'exactly five model requests');
    assert.equal(t.model.max(), 1, 'never two turns at once');
    assert.equal(t.model.requests[1].last.role, 'user', 'the typed turn went first');
    for (const m of [...turnsOn(client, 'turn/started'), ...turnsOn(client, 'turn/completed')]) assert.equal(m.params.threadId, thread);
    const got = boardEvents(t.model);
    assert.deepEqual(got.map((e) => e.name), ['hylla_board_event', 'hylla_board_event', 'hylla_board_event', 'hylla_board_event']);
    assert.deepEqual(got.map((e) => e.board_event), [
      { kind: 'comment', card_id: 'card-0', item_id: 'item-0', author: 'Fixture Zero', to: [RECIPIENT], text: 'Sent before the TUI had a thread.' },
      { kind: 'comment', card_id: 'card-A', item_id: 'item-A', author: 'Fixture Alpha', to: [RECIPIENT], text: 'First line.\nSecond line.' },
      { kind: 'question', card_id: 'card-B', item_id: 'item-B', author: 'Fixture Beta', to: ['other', RECIPIENT], text: 'Literal: "two"; λ.', title: 'Which one?', questionId: 'item-B' },
      { kind: 'card', card_id: 'card-C', item_id: 'item-C', author: 'Fixture Gamma', to: [RECIPIENT], text: 'A new card for you.', title: 'Card C' },
    ]);
    assert.deepEqual(got[1].after_reading, { tool: 'hylla_card_ack', card_key: 'card-A', item_id: 'item-A' });
    assert.equal(client.seen.filter((m) => typeof m.id === 'string' && m.id.startsWith('hylla-')).length, 0, 'relay replies never reach the TUI');
    assert.equal(t.relay.stats.failed, 0);
    assert.equal(t.relay.stats.duplicates, 1);
    assert.equal(t.relay.stats.wrongRecipient, 1);
    assert.equal(t.relay.stats.delivered, 4);
    // Items the tee did not pass on are reported to the TUI by card and item id.
    assert.deepEqual([...t.relay.stats.unread].sort(), ['item-M', 'item-W']);
    assert.ok(client.seen.some((m) => m.method === 'warning' && /item-W on card card-W.*hylla_card_get/.test(m.params.message)), 'the TUI is told of item-W');
    const calls = await control(t.paths.ctl, { calls: true });
    assert.equal(calls.filter((c) => c.name === 'hylla_board_entry_get' && c.a.entry_id === 'item-W').length, 0, 'an item for someone else is never read');

    // The race: the person submits while an injected turn/start is on its way.
    // The stock app-server folds a turn/start that arrives during a turn into
    // that turn, so neither the typed text nor the event is lost.
    await control(t.paths.ctl, { entries: { 'item-R': { card_id: 'card-R', card_node_id: 'n-R', entry: { node_id: 'item-R', kind: 'comment', author: 'Fixture Race', body: 'Raced.', to: [RECIPIENT] } } } });
    const before = t.model.requests.length;
    evSock.write(JSON.stringify({ type: 'board_event', event: { ...early, itemId: 'item-R', cardId: 'card-R', text: 'Raced.' } }) + '\n');
    await waitFor(() => t.logs.some((l) => l.includes('for item item-R')), 10000, 'the injected turn/start');
    const typed = await client.request('turn/start', { threadId: thread, input: [{ type: 'text', text: 'typed during injection' }] });
    assert.ok(typed.turn?.id, 'the typed turn/start is answered, not refused');
    await waitFor(() => t.relay.stats.delivered === 5 && turnsOn(client, 'turn/completed').length >= 6 && t.model.requests.length > before, 30000, 'the raced turn; ' + t.logs.join(' | '));
    await sleep(1500);
    const raced = t.model.requests.slice(before).map((r) => JSON.stringify(r.last) + JSON.stringify(r.input ?? ''));
    const sawEvent = t.model.requests.slice(before).some((r) => r.inputs.some((i) => i.type === 'function_call_output' && i.output.includes('item-R')));
    const sawTyped = t.model.requests.slice(before).some((r) => r.inputs.some((i) => i.role === 'user' && JSON.stringify(i.content).includes('typed during injection')));
    assert.ok(sawEvent && sawTyped, 'both the event and the typed text reached the model: ' + raced.join(' || '));
    assert.equal(t.model.max(), 1, 'never two model requests at once');

    // A resume stops delivery, and the TUI is told with a warning it draws.
    client.send({ id: 'resume-1', method: 'thread/resume', params: { threadId: thread } });
    await waitFor(() => client.seen.some((m) => m.method === 'warning' && /no longer reach this terminal/.test(m.params.message)), 10000, 'the stop warning');
    assert.equal(t.relay.stats.refused, 'the TUI sent thread/resume');

    // A second TUI connection is refused.
    const second = await new Promise((r) => { const s = net.connect(t.paths.tui); let b = ''; s.on('connect', () => s.write('GET /rpc HTTP/1.1\r\nUpgrade: websocket\r\n\r\n')); s.on('data', (c) => (b += c)); s.on('close', () => r(b)); s.on('error', () => r(b)); });
    assert.match(second, /^HTTP\/1\.1 409/);
    evSock.destroy();
    client.close();
  } finally {
    await t.cleanup();
  }
});

// macOS `script` needs a terminal on its own stdin, which a test runner does
// not have, so a few lines of the system python give the TUI its terminal.
const PYTHON = '/usr/bin/python3';
const PTY = "import os,sys,select,struct,fcntl,termios\npid,fd=os.forkpty()\nif pid==0:\n    fcntl.ioctl(0,termios.TIOCSWINSZ,struct.pack('HHHH',40,120,0,0))\n    os.execv(sys.argv[1],sys.argv[1:])\nwatch=[fd,0]\nwhile True:\n    r,_,_=select.select(watch,[],[])\n    if fd in r:\n        try:\n            d=os.read(fd,65536)\n        except OSError:\n            break\n        if not d:\n            break\n        os.write(1,d)\n    if 0 in r:\n        d=os.read(0,65536)\n        if not d:\n            watch=[fd]\n        else:\n            os.write(fd,d)\n_,st=os.waitpid(pid,0)\nsys.exit(os.waitstatus_to_exitcode(st))\n";
const hasPython = existsSync(PYTHON);

test('the real codex --remote TUI shows a turn the relay started', { timeout: 120000, skip: !hasPython && 'no ' + PYTHON }, async () => {
  const t = await setup();
  let tui;
  try {
    const args = ['-I', '-c', PTY, CODEX, '--remote', 'unix://' + t.paths.tui, ...flags(modelConfig(t.model.port)), '-c', 'projects.' + JSON.stringify(t.paths.root) + '.trust_level="trusted"'];
    tui = spawn(PYTHON, args, { cwd: t.paths.root, env: { ...t.env, TERM: 'xterm-256color' }, stdio: ['pipe', 'pipe', 'pipe'] });
    let screen = '';
    tui.stdout.on('data', (c) => {
      screen = (screen + c).slice(-200000);
      // The terminal's answers the TUI asks for at start.
      const s = c.toString('latin1');
      if (s.includes('\x1b[6n')) tui.stdin.write('\x1b[1;1R');
      if (s.includes('\x1b[?u')) tui.stdin.write('\x1b[?0u');
      if (s.includes('\x1b[c')) tui.stdin.write('\x1b[?62;22c');
    });
    tui.stderr.on('data', (c) => { screen = (screen + c).slice(-200000); });
    const plain = () => screen.replace(/\x1b\[[0-9;?]*[ -\/]*[@-~]/g, '').replace(/\x1b[\]P][^\x07\x1b]*(\x07|\x1b\\)/g, '');
    await waitFor(() => t.relay.stats.bound, 60000, 'the TUI to start its thread; relay: ' + t.logs.join(' | ') + '; screen: ' + plain().slice(-1500));
    await waitFor(() => existsSync(t.paths.ctl), 30000, 'the fake serve');
    await sleep(2000);
    await control(t.paths.ctl, { entries: { 'item-T': { card_id: 'card-T', card_node_id: 'n-T', entry: { node_id: 'item-T', kind: 'comment', author: 'Fixture Tui', body: 'Wake up.', to: [RECIPIENT] } } } });
    await control(t.paths.ctl, { emit: note('comment', 'card-T', 'item-T', RECIPIENT) });
    await waitFor(() => boardEvents(t.model).length === 1, 30000, 'the model request; relay: ' + t.logs.join(' | '));
    assert.equal(boardEvents(t.model)[0].board_event.item_id, 'item-T');
    // The TUI draws spaces as cursor moves, so the text is matched without them.
    await waitFor(() => plain().replace(/\s+/g, '').includes('RELAYEDitem-T'), 30000, 'the TUI to show the reply; screen: ' + plain().slice(-2000));
    assert.equal(t.relay.stats.delivered, 1);
    // A relay warning is drawn by the real TUI, as the app-server's own warnings are.
    // This TUI counts warnings in its footer and lists them on F2.
    const flat = () => plain().replace(/\s+/g, '');
    const counted = () => Math.max(0, ...[...flat().matchAll(/⚠(\d+)warnings?/g)].map((m) => Number(m[1])));
    const before = counted();
    assert.equal(t.relay.warn('Fixture relay warning 7f3a'), true);
    await waitFor(() => counted() > before, 15000, 'the TUI to count the warning (was ' + before + '); screen: ' + plain().slice(-1500));
    // F2 opens the list at its first warning; the arrow keys walk it.
    tui.stdin.write('\x1bOQ');
    await waitFor(() => /Warnings·\d+of\d+/.test(flat()), 10000, 'the warning list; screen: ' + plain().slice(-1500));
    // The TUI redraws only changed cells, so a letter the screen already held can be missing.
    const shown = () => /Fixture\S{0,8}warning7f3a/.test(flat());
    for (let i = 0; i < 4 && !shown(); i++) { tui.stdin.write('\x1b[C'); await sleep(700); }
    assert.ok(shown(), 'the TUI lists the relay warning; screen: ' + plain().slice(-1500));
    // A lost item is also told to the model, in a turn the stock app-server runs.
    const evSock = net.connect(t.paths.ev);
    await new Promise((r) => evSock.on('connect', r));
    evSock.write(JSON.stringify({ type: 'board_unread', cardId: 'card-U', itemId: 'item-U', reason: 'a read that failed for the test' }) + '\n');
    const told = await waitFor(() => t.model.requests.map((r) => r.last).find((l) => l?.type === 'function_call_output' && l.output.includes('board_items_not_delivered')), 30000, 'the loss notice; relay: ' + t.logs.join(' | '));
    const n = JSON.parse(told.output);
    assert.deepEqual(n.board_items_not_delivered.map((i) => [i.card_id, i.item_id]), [['card-U', 'item-U']]);
    assert.match(n.what_to_do, /hylla_card_get.*hylla_card_ack/);
    await waitFor(() => t.relay.stats.notices === 1, 5000, 'the notice counted');
    evSock.destroy();
  } finally {
    if (tui && tui.exitCode === null) { const done = new Promise((r) => tui.on('close', r)); tui.kill('SIGTERM'); await Promise.race([done, sleep(5000)]); if (tui.exitCode === null) tui.kill('SIGKILL'); }
    await t.cleanup();
  }
});

test('launch.mjs runs the whole chain in a terminal and removes its folder', { timeout: 120000, skip: !hasPython && 'no ' + PYTHON }, async () => {
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'cxb-l-')));
  const home = join(root, 'home');
  mkdirSync(home);
  const ctl = join(root, 'ctl.sock');
  const model = await startModel();
  let tui;
  try {
    // The fixture provider for the app-server comes from CODEX_HOME's config.
    // The person's own board server entry, which the launcher wraps: its env,
    // cwd and timeout reach the serve, and the board name comes from its args.
    const serveCwd = join(root, 'serve-cwd');
    mkdirSync(serveCwd);
    const toml = Object.entries(modelConfig(model.port)).map(([k, v]) => k + ' = ' + JSON.stringify(v)).join('\n')
      + '\n[projects.' + JSON.stringify(root) + ']\ntrust_level = "trusted"\n'
      + '[mcp_servers.hylla_board]\ncommand = ' + JSON.stringify(process.execPath)
      + '\nargs = ' + JSON.stringify([join(HERE, 'fixtures/fake-hylla-serve.mjs'), '--control', ctl, '--board-channel', RECIPIENT])
      + '\ncwd = ' + JSON.stringify(serveCwd) + '\ntool_timeout_sec = 60\n[mcp_servers.hylla_board.env]\nFIXTURE_TABLE = "table-value"\n';
    writeFileSync(join(home, 'config.toml'), toml);
    const passValue = 'pass-value-' + randomBytes(6).toString('hex');
    tui = spawn(PYTHON, ['-I', '-c', PTY, process.execPath, join(HERE, 'launch.mjs'), '--codex', CODEX, '--mcp-env', 'FIXTURE_PASS'],
      { cwd: root, env: { HOME: home, CODEX_HOME: home, TMPDIR: root + '/', PATH: '/opt/homebrew/bin:/usr/bin:/bin', TERM: 'xterm-256color', FIXTURE_PASS: passValue }, stdio: ['pipe', 'pipe', 'pipe'] });
    let screen = '';
    tui.stdout.on('data', (c) => {
      screen = (screen + c).slice(-200000);
      const s = c.toString('latin1');
      if (s.includes('\x1b[6n')) tui.stdin.write('\x1b[1;1R');
      if (s.includes('\x1b[?u')) tui.stdin.write('\x1b[?0u');
      if (s.includes('\x1b[c')) tui.stdin.write('\x1b[?62;22c');
    });
    tui.stderr.on('data', (c) => { screen += c; });
    const closed = new Promise((r) => tui.on('close', (code) => r(code)));
    const plain = () => screen.replace(/\x1b\[[0-9;?<>=]*[ -\/]*[@-~]/g, '').replace(/\s+/g, '');
    await waitFor(() => existsSync(ctl), 60000, 'the serve under the launcher; screen: ' + plain().slice(-1500));
    await waitFor(() => plain().includes('AskCodex'), 30000, 'the TUI prompt');
    await sleep(2000);
    await control(ctl, { entries: { 'item-L': { card_id: 'card-L', card_node_id: 'n-L', entry: { node_id: 'item-L', kind: 'comment', author: 'Fixture Launch', body: 'Wake up.', to: [RECIPIENT] } } } });
    await control(ctl, { emit: note('comment', 'card-L', 'item-L', RECIPIENT) });
    await waitFor(() => plain().includes('RELAYEDitem-L'), 30000, 'the TUI to show the reply; screen: ' + plain().slice(-1500));
    assert.deepEqual(boardEvents(model).map((e) => e.board_event.item_id), ['item-L']);
    // --mcp-env passes a name: the serve gets the value, and no argv holds it.
    assert.deepEqual(await control(ctl, { env: 'FIXTURE_PASS' }), { value: passValue });
    // The wrapped entry's own keys reach the serve behind the tee.
    assert.deepEqual(await control(ctl, { env: 'FIXTURE_TABLE' }), { value: 'table-value' });
    assert.deepEqual(await control(ctl, { cwd: true }), { cwd: serveCwd });
    assert.deepEqual((await control(ctl, { argv: true })).argv, ['--control', ctl, '--board-channel', RECIPIENT]);
    const procs = execFileSync('/bin/ps', ['-axww', '-o', 'args='], { encoding: 'utf8' }).split('\n');
    assert.ok(procs.some((l) => l.includes(join(HERE, 'mcp-tee.mjs')) && l.includes('--recipient ' + RECIPIENT + ' -- ' + process.execPath + ' ' + join(HERE, 'fixtures/fake-hylla-serve.mjs'))), 'the tee runs the entry\'s command');
    const { pid: servePid } = await control(ctl, { pid: true });
    assert.ok(!execFileSync('/bin/ps', ['-axww', '-o', 'args='], { encoding: 'utf8' }).includes(passValue), 'the value is in no process argv');
    // ^C twice quits the TUI; the launcher then removes its folder.
    tui.stdin.write('\x03'); await sleep(500); tui.stdin.write('\x03');
    const code = await Promise.race([closed, sleep(20000).then(() => 'timeout')]);
    assert.equal(code, 0, 'launcher exit; screen: ' + plain().slice(-800));
    assert.match(plain(), /codex-board:delivered1boardevent/);
    assert.doesNotMatch(plain(), /gaveupwaiting/);
    // The launcher waited for the board server under the app-server to stop.
    assert.throws(() => process.kill(servePid, 0), /ESRCH/, 'the serve is gone when the launcher ends');
    assert.deepEqual(readdirSync(root).filter((n) => n.startsWith('cxb-')), [], 'the private folder is removed');
  } finally {
    if (tui && tui.exitCode === null) { tui.kill('SIGTERM'); await sleep(1000); if (tui.exitCode === null) tui.kill('SIGKILL'); }
    await model.close();
    rmSync(root, { recursive: true, force: true });
  }
});


// ---- Cases against a scripted app-server. These use a hand-written upstream
// and a hand-written TUI client, not the stock programs: they pin timings and
// refusals the stock app-server does not produce on demand.

// One WebSocket frame, masked as a client sends it or unmasked as a server does.
function frame(text, { op = 1, fin = true, mask = false } = {}) {
  const payload = Buffer.from(text, 'utf8');
  if (payload.length >= 126) throw new Error('test frames stay short');
  const head = Buffer.from([(fin ? 0x80 : 0) | op, payload.length | (mask ? 0x80 : 0)]);
  if (!mask) return Buffer.concat([head, payload]);
  const key = randomBytes(4);
  return Buffer.concat([head, key, Buffer.from(payload.map((b, i) => b ^ key[i & 3]))]);
}

// A scripted app-server on a unix socket. handle(msg, api) answers each whole
// message; api.reply / api.send write whole server frames.
async function fakeUpstream(path, handle) {
  const got = { messages: [], frames: [] };
  let sock = null;
  const api = {
    got,
    send: (m) => sock.write(encodeFrame(JSON.stringify(m), false)),
    reply: (id, result) => api.send({ id, result }),
    error: (id, message) => api.send({ id, error: { code: -32600, message } }),
    raw: (b) => sock.write(b),
  };
  const server = net.createServer((s) => {
    sock = s;
    let head = Buffer.alloc(0), up = false, parts = [];
    const reader = new FrameReader((f) => {
      got.frames.push({ op: f.op, fin: f.fin, at: Date.now() });
      if (f.op >= 8) return;
      parts.push(f);
      if (!f.fin) return;
      const msg = JSON.parse(Buffer.concat(parts.map((x) => x.payload)).toString('utf8'));
      parts = [];
      msg.at = Date.now();
      got.messages.push(msg);
      handle(msg, api);
    });
    s.on('error', () => {});
    s.on('data', (c) => {
      if (up) return reader.push(c);
      head = Buffer.concat([head, c]);
      const end = head.indexOf('\r\n\r\n');
      if (end < 0) return;
      const key = /sec-websocket-key:\s*(\S+)/i.exec(head.subarray(0, end).toString())?.[1] ?? '';
      s.write('HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ' + acceptKey(key) + '\r\n\r\n');
      up = true;
      const rest = head.subarray(end + 4);
      if (rest.length) reader.push(rest);
    });
  });
  await new Promise((r) => server.listen(path, r));
  return { ...api, close: () => { sock?.destroy(); return new Promise((r) => server.close(r)); } };
}

async function scripted(handle, opts = {}) {
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'cxb-s-')));
  const paths = { as: join(root, 'as.sock'), tui: join(root, 'tui.sock'), ev: join(root, 'ev.sock') };
  const up = await fakeUpstream(paths.as, handle);
  const logs = [];
  const relay = await startRelay({ tuiSocket: paths.tui, upstreamSocket: paths.as, eventSocket: paths.ev, recipients: opts.recipients ?? [RECIPIENT], log: (s) => logs.push(s), retryBaseMs: opts.retryBaseMs ?? 200, staleBusyMs: opts.staleBusyMs, lossNotices: opts.lossNotices ?? true });
  const client = await tuiClient(paths.tui);
  await client.request('initialize', {}, 'initialize');
  const started = await client.request('thread/start', {}, 'ts-1');
  await waitFor(() => relay.stats.bound, 5000, 'binding');
  return { root, paths, up, relay, logs, client, thread: started.thread.id, cleanup: async () => { client.close(); relay.close(); await up.close(); rmSync(root, { recursive: true, force: true }); } };
}

const ev = (itemId, to = [RECIPIENT]) => ({ kind: 'comment', cardId: 'card-' + itemId, itemId, author: 'Fixture', to, text: 'text of ' + itemId });
const injected = (up) => up.got.messages.filter((m) => typeof m.id === 'string' && m.id.startsWith('hylla-relay-'));
const itemOf = (m) => JSON.parse(m.params.toolOutput.output).board_event?.item_id;
const noticeOf = (m) => JSON.parse(m.params.toolOutput.output).board_items_not_delivered;

// The basic handler: initialize, thread/start, and a turn that ends after `ms`.
function basics(msg, api, ms = 50) {
  if (msg.method === 'initialize') return api.reply(msg.id, {}), true;
  if (msg.method === 'thread/start') return api.reply(msg.id, { thread: { id: 'th-1' } }), true;
  if (msg.method === 'turn/start') {
    const turn = { id: 'turn-' + msg.id };
    api.reply(msg.id, { turn });
    api.send({ method: 'turn/started', params: { threadId: 'th-1', turn } });
    setTimeout(() => api.send({ method: 'turn/completed', params: { threadId: 'th-1', turn } }), ms);
    return true;
  }
  return false;
}

test('a refused turn/start backs off, then delivers; after three refusals the TUI is told to read and ack the item', { timeout: 30000 }, async () => {
  const refuse = { 'item-R': 1, 'item-F': 3 };
  const s = await scripted((msg, api) => {
    if (msg.method === 'turn/start' && String(msg.id).startsWith('hylla-relay-')) {
      const item = itemOf(msg);
      if (refuse[item] > 0) { refuse[item]--; return api.error(msg.id, 'refused for the test'); }
    }
    basics(msg, api);
  });
  try {
    assert.equal(s.relay.offer(ev('item-R')), 'queued');
    await waitFor(() => s.relay.stats.delivered === 1, 5000, 'item-R; ' + s.logs.join(' | '));
    const r = injected(s.up);
    assert.equal(r.length, 2);
    assert.ok(r[1].at - r[0].at >= 180, 'the retry waited for the backoff: ' + (r[1].at - r[0].at) + ' ms');
    await sleep(300);

    assert.equal(s.relay.offer(ev('item-F')), 'queued');
    await waitFor(() => s.relay.stats.failed === 1, 5000, 'item-F to fail; ' + s.logs.join(' | '));
    const f = injected(s.up).filter((m) => itemOf(m) === 'item-F');
    assert.equal(f.length, 3, 'three tries');
    assert.ok(f[1].at - f[0].at >= 180 && f[2].at - f[1].at >= 380, 'the pause doubles: ' + (f[1].at - f[0].at) + ', ' + (f[2].at - f[1].at));
    assert.deepEqual(s.relay.stats.lost, ['item-F']);
    assert.ok(s.logs.some((l) => l.includes('item item-F not delivered')), 'the loss names the item');
    const warning = await waitFor(() => s.client.seen.find((m) => m.method === 'warning' && m.params.message.includes('item-F')), 2000, 'the warning in the TUI');
    // The serve hands an item over once, so the warning says how to reach it, and never that it comes again.
    for (const want of ['card-item-F', 'hylla_card_get', 'hylla_card_ack', 'does not send it here again']) assert.ok(warning.params.message.includes(want), want + ' in: ' + warning.params.message);
    assert.doesNotMatch(warning.params.message, /sends it again while/);
    // The model is told too, in one turn of its own: the footer warning is easy to miss.
    await waitFor(() => s.relay.stats.notices === 1, 3000, 'the loss notice; ' + s.logs.join(' | '));
    const notices = injected(s.up).filter((m) => noticeOf(m));
    assert.equal(notices.length, 1);
    assert.deepEqual(noticeOf(notices[0]).map((i) => [i.card_id, i.item_id]), [['card-item-F', 'item-F']]);
    assert.match(JSON.parse(notices[0].params.toolOutput.output).what_to_do, /hylla_card_get.*hylla_card_ack/);

    // Once delivered, an item is a duplicate.
    assert.equal(s.relay.offer(ev('item-R')), 'duplicate');
    assert.equal(s.client.seen.filter((m) => typeof m.id === 'string' && m.id.startsWith('hylla-')).length, 0, 'relay replies never reach the TUI');
  } finally { await s.cleanup(); }
});

test('the person types while an event is injected: the typed turn is never dropped and the event waits for idle', { timeout: 30000 }, async () => {
  // A server that refuses a turn/start while another turn runs, the stricter
  // case; the stock app-server folds it into the running turn instead (see the
  // first test).
  let active = null, heldRelay = null;
  const s = await scripted((msg, api) => {
    if (msg.method === 'turn/start') {
      const own = String(msg.id).startsWith('hylla-relay-');
      if (own && !active && !heldRelay) { heldRelay = msg; return; }
      if (active) return api.error(msg.id, 'a turn is already running');
      const turn = { id: 'turn-' + msg.id };
      active = turn;
      api.reply(msg.id, { turn });
      api.send({ method: 'turn/started', params: { threadId: 'th-1', turn } });
      // The relay's held request is answered while the typed turn runs.
      if (heldRelay) { const h = heldRelay; heldRelay = 'done'; setTimeout(() => api.error(h.id, 'a turn is already running'), 20); }
      setTimeout(() => { active = null; api.send({ method: 'turn/completed', params: { threadId: 'th-1', turn } }); }, 300);
      return;
    }
    basics(msg, api);
  });
  try {
    s.relay.offer(ev('item-T'));
    await waitFor(() => heldRelay && heldRelay !== 'done', 2000, 'the injected turn/start');
    const typed = await s.client.request('turn/start', { threadId: s.thread, input: [{ type: 'text', text: 'typed' }] });
    assert.equal(typed.turn.id, 'turn-tui-1', 'the typed turn started');
    await waitFor(() => s.relay.stats.delivered === 1, 5000, 'the event after idle; ' + s.logs.join(' | '));
    const order = s.up.got.messages.filter((m) => m.method === 'turn/start').map((m) => m.id);
    assert.deepEqual(order, ['hylla-relay-1', 'tui-1', 'hylla-relay-2']);
    const done = s.up.got.messages.find((m) => m.id === 'hylla-relay-2');
    assert.ok(s.logs.some((l) => l.includes('waits for the running turn')), 'the refusal waited for idle');
    assert.equal(s.relay.stats.failed, 0, 'a refusal while a turn runs is no failed try');
    assert.ok(done, 'retried');
  } finally { await s.cleanup(); }
});

test('a refusal while a long turn runs waits for its end, however long, and counts as no try', { timeout: 30000 }, async () => {
  // The server refuses every relay turn/start while its turn runs. The turn
  // runs far longer than the backoff and keeps sending deltas.
  let active = false;
  const s = await scripted((msg, api) => {
    if (msg.method === 'turn/start' && String(msg.id).startsWith('hylla-relay-')) {
      if (active) return api.error(msg.id, 'a turn is already running');
      if (injected(s.up).length === 1) {
        // The first try meets a turn the TUI's own client did not start.
        active = true;
        const turn = { id: 'turn-long' };
        api.send({ method: 'turn/started', params: { threadId: 'th-1', turn } });
        const tick = setInterval(() => api.send({ method: 'item/agentMessage/delta', params: { threadId: 'th-1', turnId: 'turn-long', delta: '.' } }), 100);
        setTimeout(() => { clearInterval(tick); active = false; api.send({ method: 'turn/completed', params: { threadId: 'th-1', turn } }); }, 2000);
        return api.error(msg.id, 'a turn is already running');
      }
    }
    basics(msg, api);
  }, { retryBaseMs: 20, staleBusyMs: 500 });
  try {
    assert.equal(s.relay.offer(ev('item-B')), 'queued');
    await waitFor(() => s.relay.stats.delivered === 1, 10000, 'item-B; ' + s.logs.join(' | '));
    const tries = injected(s.up);
    assert.equal(tries.length, 2, 'one refusal, then one try after the turn ended: ' + s.logs.join(' | '));
    assert.ok(tries[1].at - tries[0].at >= 1800, 'the retry waited for the turn to end: ' + (tries[1].at - tries[0].at) + ' ms');
    assert.equal(s.relay.stats.failed, 0);
    assert.ok(!s.logs.some((l) => l.includes('sent nothing')), 'a turn that sends deltas is not stale');
  } finally { await s.cleanup(); }
});

test('a thread that looks busy but sends nothing gets one try per quiet period, and a later accepted try delivers', { timeout: 30000 }, async () => {
  // The server reports its thread active and never sends its end. It refuses
  // relay turn/starts until 0.75 s have passed, then accepts: two refused
  // stale tries, then the third is accepted.
  let t0 = 0;
  const s = await scripted((msg, api) => {
    if (msg.method === 'turn/start' && String(msg.id).startsWith('hylla-relay-')) {
      if (!t0) { t0 = Date.now(); api.send({ method: 'thread/status/changed', params: { threadId: 'th-1', status: { type: 'active', activeFlags: [] } } }); }
      if (Date.now() - t0 < 750) return api.error(msg.id, 'a turn is already running');
    }
    basics(msg, api, 30);
  }, { retryBaseMs: 20, staleBusyMs: 300 });
  try {
    assert.equal(s.relay.offer(ev('item-S')), 'queued');
    await waitFor(() => s.relay.stats.delivered === 1, 10000, 'item-S; ' + s.logs.join(' | '));
    const tries = injected(s.up);
    assert.equal(tries.length, 4, 'one try that met the busy thread, then one per quiet period: ' + s.logs.join(' | '));
    for (let i = 2; i < tries.length; i++) assert.ok(tries[i].at - tries[i - 1].at >= 280, 'try ' + i + ' waited the quiet period: ' + (tries[i].at - tries[i - 1].at));
    assert.equal(s.relay.stats.failed, 0);
    assert.ok(s.logs.some((l) => l.includes('sent nothing')) && s.logs.some((l) => l.includes('stale busy state was cleared')), s.logs.join(' | '));
    // The cleared state lets the next item go at once.
    assert.equal(s.relay.offer(ev('item-S2')), 'queued');
    await waitFor(() => s.relay.stats.delivered === 2, 3000, 'item-S2; ' + s.logs.join(' | '));
  } finally { await s.cleanup(); }
});

test('a stale-busy try that is always refused counts as a try: the item is lost and named, and the next item is tried', { timeout: 30000 }, async () => {
  // The thread reports itself active and never ends; every relay turn/start is refused.
  let active = false;
  const s = await scripted((msg, api) => {
    if (msg.method === 'turn/start' && String(msg.id).startsWith('hylla-relay-')) {
      if (!active) { active = true; api.send({ method: 'thread/status/changed', params: { threadId: 'th-1', status: { type: 'active', activeFlags: [] } } }); }
      return api.error(msg.id, 'thread not loaded');
    }
    basics(msg, api);
  }, { retryBaseMs: 20, staleBusyMs: 200, lossNotices: false });
  try {
    assert.equal(s.relay.offer(ev('item-X')), 'queued');
    assert.equal(s.relay.offer(ev('item-Y')), 'queued');
    await waitFor(() => s.relay.stats.failed === 1, 5000, 'item-X lost; ' + s.logs.join(' | '));
    assert.deepEqual(s.relay.stats.lost, ['item-X']);
    const forX = injected(s.up).filter((m) => itemOf(m) === 'item-X');
    assert.equal(forX.length, 4, 'one try that met the busy thread, then three counted stale tries: ' + s.logs.join(' | '));
    for (let i = 2; i < forX.length; i++) assert.ok(forX[i].at - forX[i - 1].at >= 180, 'stale try ' + i + ' waited the quiet period');
    assert.ok(s.client.seen.some((m) => m.method === 'warning' && m.params.message.includes('item-X')), 'the TUI is told to read item-X by hand');
    // The next item is no longer stuck behind it.
    await waitFor(() => injected(s.up).some((m) => itemOf(m) === 'item-Y'), 3000, 'a try for item-Y; ' + s.logs.join(' | '));
  } finally { await s.cleanup(); }
});

test('a TUI review/start whose turn runs on another thread does not hold delivery; one on the bound thread does until it ends', { timeout: 30000 }, async () => {
  let reviewOn = 'th-review', completedAt = 0;
  const s = await scripted((msg, api) => {
    if (msg.method === 'review/start') {
      const turn = { id: 'turn-' + msg.id };
      api.reply(msg.id, { reviewThreadId: reviewOn, turn });
      api.send({ method: 'turn/started', params: { threadId: reviewOn, turn } });
      // The review on another thread never ends while the test runs.
      if (reviewOn === 'th-1') setTimeout(() => { completedAt = Date.now(); api.send({ method: 'turn/completed', params: { threadId: 'th-1', turn } }); }, 800);
      return;
    }
    basics(msg, api);
  });
  try {
    await s.client.request('review/start', { threadId: s.thread, target: { type: 'uncommittedChanges' } });
    assert.equal(s.relay.offer(ev('item-V1')), 'queued');
    await waitFor(() => s.relay.stats.delivered === 1, 5000, 'item-V1 despite the detached review; ' + s.logs.join(' | '));

    await sleep(200);
    reviewOn = 'th-1';
    await s.client.request('review/start', { threadId: s.thread, target: { type: 'uncommittedChanges' } });
    assert.equal(s.relay.offer(ev('item-V2')), 'queued');
    await waitFor(() => s.relay.stats.delivered === 2, 5000, 'item-V2 after the inline review; ' + s.logs.join(' | '));
    const v2 = injected(s.up).find((m) => itemOf(m) === 'item-V2');
    assert.ok(completedAt && v2.at >= completedAt, 'item-V2 waited for the review on the bound thread');
  } finally { await s.cleanup(); }
});

test('many second connections that close at once do not crash the relay', { timeout: 30000 }, async () => {
  const s = await scripted((msg, api) => basics(msg, api));
  try {
    for (let round = 0; round < 4; round++) {
      await Promise.all(Array.from({ length: 50 }, (_, i) => new Promise((r) => {
        const c = net.connect(s.paths.tui);
        c.on('error', () => r());
        c.on('close', () => r());
        // Half close before writing, half after a partial request.
        c.on('connect', () => { if (i % 2) c.write('GET / HTTP/1.1\r\n'); c.destroy(); });
      })));
    }
    await sleep(200);
    assert.ok(s.relay.stats.rejectedConnections >= 20, 'rejected: ' + s.relay.stats.rejectedConnections);
    assert.equal(s.relay.offer(ev('item-E')), 'queued');
    await waitFor(() => s.relay.stats.delivered === 1, 5000, 'delivery after the flood; ' + s.logs.join(' | '));
  } finally { await s.cleanup(); }
});

test('an item whose turn/start is on its way when the TUI drops is counted as lost and named', { timeout: 30000 }, async () => {
  const s = await scripted((msg, api) => {
    // The relay's turn/start never gets a reply.
    if (msg.method === 'turn/start' && String(msg.id).startsWith('hylla-relay-')) return;
    basics(msg, api);
  });
  try {
    s.relay.offer(ev('item-I'));
    s.relay.offer(ev('item-Q'));
    await waitFor(() => injected(s.up).length === 1, 3000, 'the injected turn/start');
    s.client.close();
    await waitFor(() => s.relay.stats.failed === 2, 3000, 'both lost; ' + s.logs.join(' | '));
    assert.deepEqual([...s.relay.stats.lost].sort(), ['item-I', 'item-Q']);
    assert.ok(s.logs.some((l) => l.includes('item item-I not delivered') && l.includes('on its way')), s.logs.join(' | '));
  } finally { await s.cleanup(); }
});

test('relay.close() counts what is still queued or on its way as lost', { timeout: 30000 }, async () => {
  const s = await scripted((msg, api) => {
    if (msg.method === 'turn/start' && String(msg.id).startsWith('hylla-relay-')) return;
    basics(msg, api);
  });
  try {
    s.relay.offer(ev('item-C1'));
    s.relay.offer(ev('item-C2'));
    await waitFor(() => injected(s.up).length === 1, 3000, 'the injected turn/start');
    s.relay.close();
    assert.deepEqual([...s.relay.stats.lost].sort(), ['item-C1', 'item-C2']);
  } finally { await s.cleanup(); }
});

test('an item on its way after a refused binding is counted as lost when the TUI drops or the relay closes', { timeout: 30000 }, async () => {
  for (const ending of ['the TUI drops', 'the relay closes']) {
    const s = await scripted((msg, api) => {
      // The relay's turn/start never gets a reply.
      if (msg.method === 'turn/start' && String(msg.id).startsWith('hylla-relay-')) return;
      basics(msg, api);
    });
    try {
      s.relay.offer(ev('item-K'));
      await waitFor(() => injected(s.up).length === 1, 3000, ending + ': the injected turn/start');
      // The person types /resume: delivery stops, but the item's reply could still come.
      s.client.send({ id: 'resume-1', method: 'thread/resume', params: { threadId: s.thread } });
      await waitFor(() => s.relay.stats.refused, 3000, ending + ': the refusal');
      assert.equal(s.relay.stats.failed, 0, ending + ': not lost while its reply may come');
      if (ending === 'the TUI drops') { s.client.close(); await waitFor(() => s.relay.stats.failed === 1, 3000, ending + ': counted; ' + s.logs.join(' | ')); }
      else s.relay.close();
      assert.deepEqual(s.relay.stats.lost, ['item-K'], ending);
      assert.ok(s.logs.some((l) => l.includes('item item-K not delivered') && l.includes('on its way')), ending + ': ' + s.logs.join(' | '));
    } finally { await s.cleanup(); }
  }
});

test('frames split across chunks and fragmented messages pass whole, and nothing is injected inside a TUI message', { timeout: 30000 }, async () => {
  let held = null;
  const s = await scripted((msg, api) => {
    if (msg.id === 'tui-split') return api.reply(msg.id, { ok: true });
    if (msg.method === 'turn/start' && msg.id === 'tui-frag') {
      // The turn ends with a fragmented turn/completed with a ping inside it.
      const turn = { id: 'turn-frag' };
      api.reply(msg.id, { turn });
      held = turn;
      return;
    }
    basics(msg, api);
  });
  try {
    // A TUI frame written one byte at a time.
    const bytes = frame(JSON.stringify({ id: 'tui-split', method: 'x/y', params: {} }), { mask: true });
    const replied = new Promise((r) => { const iv = setInterval(() => { if (s.client.seen.some((m) => m.id === 'tui-split')) { clearInterval(iv); r(); } }, 20); });
    for (const b of bytes) { s.client.raw(Buffer.from([b])); await sleep(2); }
    await replied;
    assert.deepEqual(s.up.got.messages.find((m) => m.id === 'tui-split').method, 'x/y');

    // A fragmented TUI message, with an event offered between its parts.
    const text = JSON.stringify({ id: 'tui-frag', method: 'turn/start', params: { threadId: s.thread, input: [] } });
    const cut = 30;
    s.client.raw(frame(text.slice(0, cut), { fin: false, mask: true }));
    await waitFor(() => s.up.got.frames.length && s.up.got.frames.at(-1).fin === false, 2000, 'the first fragment');
    s.relay.offer(ev('item-S'));
    await sleep(300);
    assert.equal(injected(s.up).length, 0, 'nothing injected inside a TUI message');
    s.client.raw(frame(text.slice(cut, 60), { op: 0, fin: false, mask: true }));
    s.client.raw(frame('', { op: 9, mask: true }));
    s.client.raw(frame(text.slice(60), { op: 0, fin: true, mask: true }));
    await waitFor(() => s.up.got.messages.some((m) => m.id === 'tui-frag'), 2000, 'the whole TUI message');
    await waitFor(() => held, 2000, 'the TUI turn');
    await sleep(200);
    assert.equal(injected(s.up).length, 0, 'nothing injected while the TUI turn runs');

    // A fragmented server message, split in two chunks, with a ping inside.
    const done = JSON.stringify({ method: 'turn/completed', params: { threadId: 'th-1', turn: held } });
    const whole = Buffer.concat([frame(done.slice(0, 40), { fin: false }), frame('p', { op: 9 }), frame(done.slice(40), { op: 0 })]);
    s.up.raw(whole.subarray(0, 23)); await sleep(50); s.up.raw(whole.subarray(23));
    await waitFor(() => s.relay.stats.delivered === 1, 5000, 'the event after the fragmented turn/completed; ' + s.logs.join(' | '));
    assert.equal(itemOf(injected(s.up)[0]), 'item-S');
    assert.ok(s.client.seen.some((m) => m.method === 'turn/completed' && m.params.turn.id === 'turn-frag'), 'the TUI got the reassembled message');
    // The TUI's fragments reached the server back to back.
    const ops = s.up.got.frames.map((f) => f.op + (f.fin ? 'F' : '-'));
    assert.ok(ops.join(' ').includes('1- 0- 9F 0F'), 'fragments in order, a ping inside: ' + ops.join(' '));
  } finally { await s.cleanup(); }
});

test('an item addressed to an alias of the session wakes it; one for another name does not', { timeout: 30000 }, async () => {
  const names = ['b-new', 'b-old'];
  // The read-back as the tee does it.
  const entries = {
    'i-1': { card_id: 'c-1', entry: { node_id: 'i-1', author: 'dev', body: 'to the old name', to: ['b-old'] } },
    'i-2': { card_id: 'c-2', entry: { node_id: 'i-2', author: 'dev', body: 'to the new name', to: ['b-new'] } },
    'i-3': { card_id: 'c-3', entry: { node_id: 'i-3', author: 'dev', body: 'to someone else', to: ['other'] } },
  };
  const reads = [];
  const call = async (name, a) => { reads.push(a.entry_id); return entries[a.entry_id]; };
  const n = (id, to) => ({ method: 'notifications/claude/channel', params: { content: 'x', meta: { kind: 'comment', card_id: entries[id].card_id, item_id: id, to } } });
  const cases = [
    { name: 'alias', note: n('i-1', 'b-old'), names, want: 'b-old' },
    { name: 'current name', note: n('i-2', 'b-new'), names, want: 'b-new' },
    { name: 'started under the old name, item to the new', note: n('i-2', 'b-new'), names: ['b-old', 'b-new'], want: 'b-new' },
    { name: 'another name', note: n('i-3', 'other'), names, want: null },
    { name: 'no alias given', note: n('i-1', 'b-old'), names: ['b-new'], want: null },
  ];
  for (const c of cases) {
    const r = await decodeChannelEvent(c.note, c.names, call);
    if (c.want) assert.deepEqual(r.event?.to, [c.want], c.name);
    else assert.ok(r.drop, c.name + ': dropped');
  }
  assert.ok(!reads.includes('i-3'), 'an item for another name is never read');

  const s = await scripted((msg, api) => basics(msg, api), { recipients: names });
  try {
    assert.equal(s.relay.offer(ev('a-1', ['b-old'])), 'queued');
    assert.equal(s.relay.offer(ev('a-2', ['other'])), 'wrong recipient');
    await waitFor(() => s.relay.stats.delivered === 1, 5000, 'the alias item');
    assert.equal(itemOf(injected(s.up)[0]), 'a-1');
  } finally { await s.cleanup(); }
});

// The tee on its own, with this test as its MCP client over stdio.
test('mcp-tee: reads time out, a late or last reply never reaches Codex, failed reads are reported, and a serve that ignores EOF is stopped', { timeout: 60000 }, async () => {
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'cxb-e-')));
  const lines = [];
  const evServer = net.createServer((sock) => createLines(sock, (l) => lines.push(JSON.parse(l))));
  await new Promise((r) => evServer.listen(join(root, 'ev.sock'), r));
  const events = { get length() { return lines.filter((m) => m.type === 'board_event').length; } };
  const delivered = () => lines.filter((m) => m.type === 'board_event').map((m) => m.event.itemId);
  const unread = () => lines.filter((m) => m.type === 'board_unread');
  const spawnTee = (ctl, extra = []) => {
    const p = spawn(process.execPath, [join(HERE, 'mcp-tee.mjs'), '--relay', join(root, 'ev.sock'), '--recipient', 'b-new', '--recipient', 'b-old', '--read-timeout-ms', '500', '--', process.execPath, join(HERE, 'fixtures/fake-hylla-serve.mjs'), '--control', ctl, ...extra], { stdio: ['pipe', 'pipe', 'pipe'] });
    const out = { stdout: '', stderr: '' };
    p.stdout.on('data', (c) => { out.stdout += c; });
    p.stderr.on('data', (c) => { out.stderr += c; });
    const closed = new Promise((r) => p.on('close', (code) => r(code)));
    p.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'initialize', params: {} }) + '\n');
    p.stdin.write(JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' }) + '\n');
    return { p, out, closed };
  };
  const alive = (pid) => { try { process.kill(pid, 0); return true; } catch { return false; } };
  try {
    // 1. A held read times out; the next event still goes.
    const ctl = join(root, 'ctl1.sock');
    const a = spawnTee(ctl);
    await waitFor(() => existsSync(ctl), 10000, 'the fake serve');
    const entry = (id, to) => ({ card_id: 'c-' + id, entry: { node_id: id, author: 'dev', body: 'b ' + id, to } });
    await control(ctl, { entries: { 'h-1': entry('h-1', ['b-new']), 'o-1': entry('o-1', ['b-old']) }, hold: ['h-1'] });
    await control(ctl, { emit: note('comment', 'c-h-1', 'h-1', 'b-new') });
    await control(ctl, { emit: note('comment', 'c-o-1', 'o-1', 'b-old') });
    await waitFor(() => events.length === 1, 5000, 'the event after a held read; stderr: ' + a.out.stderr);
    assert.deepEqual(delivered(), ['o-1'], 'the alias item went');
    assert.match(a.out.stderr, /read of h-1 failed: hylla_board_entry_get got no reply in 500 ms/);
    await waitFor(() => unread().length === 1, 2000, 'the unread notice of h-1');
    assert.deepEqual({ ...unread()[0], reason: undefined }, { type: 'board_unread', cardId: 'c-h-1', itemId: 'h-1', reason: undefined });
    assert.match(unread()[0].reason, /no reply in 500 ms/);
    // The late reply to the timed-out read is swallowed, never passed to Codex.
    await control(ctl, { release: ['h-1'] });
    await waitFor(() => /late reply to hylla-tee-\d+ dropped/.test(a.out.stderr), 2000, 'the late reply; stderr: ' + a.out.stderr);
    // An item addressed to none of the names is not read, and is reported.
    await control(ctl, { entries: { 'x-1': entry('x-1', ['other']) } });
    await control(ctl, { emit: note('comment', 'c-x-1', 'x-1', 'other') });
    await waitFor(() => unread().some((u) => u.itemId === 'x-1'), 2000, 'the notice of x-1');
    assert.match(unread().find((u) => u.itemId === 'x-1').reason, /addressed to other/);
    assert.ok(!(await control(ctl, { calls: true })).some((c) => c.a.entry_id === 'x-1'), 'x-1 was never read');

    // 2. A read pending when the serve dies is failed, and the serve's last line gets out.
    await control(ctl, { entries: { 'h-2': entry('h-2', ['b-new']) }, hold: ['h-2'] });
    await control(ctl, { emit: note('comment', 'c-h-2', 'h-2', 'b-new') });
    await sleep(100);
    await control(ctl, { sayAndExit: { method: 'notifications/message', params: { last: 'words' } } });
    const code = await Promise.race([a.closed, sleep(5000).then(() => 'timeout')]);
    assert.equal(code, 3, 'the tee exits with the serve; stderr: ' + a.out.stderr);
    assert.match(a.out.stdout, /"last":"words"/, 'the last line was passed on');
    assert.match(a.out.stderr, /read of h-2 failed: .*the serve exited/);
    assert.ok(unread().some((u) => u.itemId === 'h-2' && /the serve exited/.test(u.reason)), 'a read failed at the serve exit is reported');
    assert.doesNotMatch(a.out.stdout, /hylla-tee-/, 'no reply to a tee read reached Codex');

    // 2b. A serve that answers a pending read and exits at once: the reply goes to the read.
    const ctl3 = join(root, 'ctl3.sock');
    const c = spawnTee(ctl3);
    await waitFor(() => existsSync(ctl3), 10000, 'the third fake serve');
    await control(ctl3, { entries: { 'l-1': entry('l-1', ['b-new']) }, hold: ['l-1'] });
    await control(ctl3, { emit: note('comment', 'c-l-1', 'l-1', 'b-new') });
    await waitFor(async () => (await control(ctl3, { calls: true })).length === 1, 2000, 'the read of l-1');
    await control(ctl3, { answerHeldAndExit: true });
    assert.equal(await Promise.race([c.closed, sleep(5000).then(() => 'timeout')]), 3, 'stderr: ' + c.out.stderr);
    await waitFor(() => delivered().includes('l-1'), 2000, 'l-1 read from the last reply; stderr: ' + c.out.stderr);
    assert.doesNotMatch(c.out.stdout, /hylla-tee-/, 'the last reply did not reach Codex');

    // 3. A serve that ignores the end of its input is stopped 5 s later.
    const ctl2 = join(root, 'ctl2.sock');
    const b = spawnTee(ctl2, ['--ignore-eof']);
    await waitFor(() => existsSync(ctl2), 10000, 'the second fake serve');
    const { pid } = await control(ctl2, { pid: true });
    const t0 = Date.now();
    b.p.stdin.end();
    const code2 = await Promise.race([b.closed, sleep(15000).then(() => 'timeout')]);
    assert.notEqual(code2, 'timeout', 'the tee exits; stderr: ' + b.out.stderr);
    assert.ok(Date.now() - t0 >= 4500, 'it waited the grace');
    assert.match(b.out.stderr, /outlived its input/);
    assert.equal(alive(pid), false, 'the serve is gone');
  } finally {
    await new Promise((r) => evServer.close(r));
    rmSync(root, { recursive: true, force: true });
  }
});

function createLines(sock, onLine) {
  let buf = '';
  sock.on('error', () => {});
  sock.on('data', (c) => { buf += c; let at; while ((at = buf.indexOf('\n')) >= 0) { onLine(buf.slice(0, at)); buf = buf.slice(at + 1); } });
}

// A codex stand-in. `--version` prints its version. `mcp get` prints the entry
// the -c mcp_servers.hylla_board.* keys make over the user's entry in
// FAKE_ENTRY, and with neither says there is none, as codex does; `app-server`
// listens only when FAKE_LISTEN is set; `--remote` ignores SIGTERM and SIGINT, as
// a TUI in raw mode does. Each mode writes its pid to <root>/<mode>.pid, and each
// run appends its program and argv to <root>/argv.log.
function writeFakeCodex(file, root, version = '0.0.1') {
  mkdirSync(join(file, '..'), { recursive: true });
  writeFileSync(file, '#!' + process.execPath + '\n' + [
    "const fs = require('fs'), net = require('net'), path = require('path');",
    'const a = process.argv.slice(2), root = ' + JSON.stringify(root) + ';',
    "if (a[0] === '--version') { process.stdout.write('codex-cli ' + " + JSON.stringify(version) + " + '\\n'); process.exit(0); }",
    "const mode = a.includes('mcp') ? 'mcp' : a[0] === 'app-server' ? 'app-server' : 'tui';",
    "fs.appendFileSync(path.join(root, 'argv.log'), JSON.stringify({ bin: process.argv[1], mode, a }) + '\\n');",
    "if (mode === 'mcp') {",
    "  const e = process.env.FAKE_ENTRY ? JSON.parse(process.env.FAKE_ENTRY) : null;",
    "  const ours = []; for (let i = 0; i < a.length; i++) if (a[i] === '-c' && a[i + 1].startsWith('mcp_servers.hylla_board.')) ours.push(a[++i]);",
    "  if (!e && !ours.length) { process.stderr.write(\"Error: No MCP server named 'hylla_board' found.\\n\"); process.exit(1); }",
    "  const t = e?.transport ?? { type: 'stdio', command: null, args: [], env: null, env_vars: [], cwd: null };",
    "  for (const s of ours) { const at = s.indexOf('='), k = s.slice(0, at), v = JSON.parse(s.slice(at + 1)); t[k.split('.').pop()] = v; }",
    "  process.stdout.write(JSON.stringify({ name: 'hylla_board', enabled: true, ...e, transport: t, enabled_tools: e?.enabled_tools ?? null, disabled_tools: null }));",
    '  process.exit(0);',
    '}',
    "fs.writeFileSync(path.join(root, mode + '.pid'), String(process.pid));",
    "if (mode === 'app-server' && process.env.FAKE_LISTEN) net.createServer(() => {}).listen(a[a.indexOf('--listen') + 1].slice('unix://'.length));",
    "if (mode === 'tui') { process.on('SIGTERM', () => {}); process.on('SIGINT', () => {}); }",
    'setInterval(() => {}, 1000);',
  ].join('\n') + '\n', { mode: 0o700 });
}

test('launch.mjs refuses bad arguments clearly and cleans up when stopped during start-up', { timeout: 30000 }, async () => {
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'cxb-a-')));
  const run = (args, env = {}) => new Promise((resolve) => {
    const p = spawn(process.execPath, [join(HERE, 'launch.mjs'), ...args], { cwd: root, env: { PATH: '/usr/bin:/bin', TMPDIR: root + '/', CODEX_HOME: join(root, 'no-codex-home'), ...env }, stdio: ['ignore', 'pipe', 'pipe'] });
    let err = '';
    p.stderr.on('data', (c) => { err += c; });
    p.on('close', (code) => resolve({ code, err }));
  });
  try {
    const cases = [
      { name: 'bad JSON', args: ['--board-name', 'n', '--serve-json', '[nope'], want: /--serve-json is not JSON/ },
      { name: 'not an array', args: ['--board-name', 'n', '--serve-json', '{"a":1}'], want: /must be a JSON array/ },
      { name: 'a value in --mcp-env', args: ['--board-name', 'n', '--mcp-env', 'K=secret'], want: /takes the name of a variable/ },
      { name: 'an unset --mcp-env', args: ['--board-name', 'n', '--mcp-env', 'NOT_SET_HERE'], want: /not set in this environment/ },
      { name: 'names differ', args: ['--board-name', 'n', '--serve-json', '["hylla","serve","--board-channel","m"]'], want: /claims --board-channel m but --board-name is n/ },
      { name: 'names differ, one word', args: ['--board-name', 'n', '--serve-json', '["hylla","serve","--board-channel=m"]'], want: /claims --board-channel m but --board-name is n/ },
      { name: 'an empty alias', args: ['--board-name', 'n', '--alias', ''], want: /--alias needs a non-empty name/ },
      { name: 'an empty board name', args: ['--board-name', ''], want: /--board-name needs a non-empty name/ },
      { name: 'an empty --board-name=', args: ['--board-name='], want: /--board-name needs a non-empty name/ },
      { name: 'an empty --alias=', args: ['--board-name=n', '--alias='], want: /--alias needs a non-empty name/ },
      { name: 'names differ, = forms', args: ['--board-name=n', '--serve-json=["hylla","serve","--board-channel","m"]'], want: /claims --board-channel m but --board-name is n/ },
      { name: 'a profile', args: ['--board-name', 'n', '--', '-p', 'x'], want: /codex app-server does not take --profile/ },
      { name: 'a profile, = form', args: ['--board-name', 'n', '--', '-m', 'm', '--profile=x'], want: /codex app-server does not take --profile/ },
      { name: 'a config option with no value', args: ['--board-name', 'n', '--', '-c'], want: /-c needs a value/ },
    ];
    for (const c of cases) {
      const r = await run(c.args);
      assert.equal(r.code, 2, c.name + ': ' + r.err);
      assert.match(r.err, c.want, c.name);
      assert.doesNotMatch(r.err, /\n\s+at /, c.name + ': no stack trace');
    }
    const fakeCodex = join(root, 'fake-codex');
    writeFakeCodex(fakeCodex, root);
    const pidOf = (mode) => Number(readFileSync(join(root, mode + '.pid'), 'utf8'));
    const gone = (pid) => { try { process.kill(pid, 0); return false; } catch { return true; } };
    const launch = (env = {}) => {
      for (const m of ['app-server', 'tui']) rmSync(join(root, m + '.pid'), { force: true });
      const p = spawn(process.execPath, [join(HERE, 'launch.mjs'), '--board-name', 'm', '--alias', 'n', '--serve-json', '["hylla","serve","--board-channel=n"]', '--codex', fakeCodex], { cwd: root, env: { PATH: '/usr/bin:/bin', TMPDIR: root + '/', CODEX_HOME: join(root, 'no-codex-home'), ...env }, stdio: ['ignore', 'pipe', 'pipe'] });
      let err = '';
      p.stderr.on('data', (c) => { err += c; });
      const closed = new Promise((r) => p.on('close', (code, signal) => r({ code, signal })));
      return { p, closed, err: () => err };
    };

    // Stopped during start-up: an app-server stand-in that never listens.
    // --alias makes the serve's --board-channel=n agree with --board-name m.
    const a = launch();
    await waitFor(() => existsSync(join(root, 'app-server.pid')) && readdirSync(root).some((n) => n.startsWith('cxb-')), 5000, 'the start-up; stderr: ' + a.err());
    a.p.kill('SIGTERM');
    assert.deepEqual(await Promise.race([a.closed, sleep(10000).then(() => 'timeout')]), { code: 1, signal: null }, a.err());
    assert.deepEqual(readdirSync(root).filter((n) => n.startsWith('cxb-')), [], 'the private folder is removed');
    await waitFor(() => gone(pidOf('app-server')), 5000, 'the app-server stand-in to stop');

    // SIGTERM while a TUI that ignores it runs: the TUI is killed 3 s later, then all is cleaned.
    const b = launch({ FAKE_LISTEN: '1' });
    await waitFor(() => existsSync(join(root, 'tui.pid')), 10000, 'the TUI stand-in; stderr: ' + b.err());
    const t0 = Date.now();
    b.p.kill('SIGTERM');
    const end = await Promise.race([b.closed, sleep(15000).then(() => 'timeout')]);
    assert.notEqual(end, 'timeout', 'the launcher ends; stderr: ' + b.err());
    assert.ok(Date.now() - t0 >= 2800, 'it gave the TUI its 3 s: ' + (Date.now() - t0));
    assert.ok(gone(pidOf('tui')), 'the TUI stand-in is killed');
    await waitFor(() => gone(pidOf('app-server')), 8000, 'the app-server stand-in to stop');
    assert.deepEqual(readdirSync(root).filter((n) => n.startsWith('cxb-')), [], 'the private folder is removed');
    assert.match(b.err(), /codex-board: delivered 0 board event\(s\)/);

    // Bad names that only the board server entry can show, with the stand-in codex.
    const fake = (args, entry) => run([...args, '--codex', fakeCodex], entry ? { FAKE_ENTRY: JSON.stringify(entry) } : {});
    const stdio = (command, args) => ({ name: 'hylla_board', enabled: true, transport: { type: 'stdio', command, args, env: null, env_vars: [], cwd: null } });
    for (const c of [
      { name: 'no entry and no name', args: [], want: /--board-name <name> is required: your Codex config has no \[mcp_servers\.hylla_board\] entry/ },
      { name: 'an entry that names no channel, and no name', args: [], entry: stdio('hylla', ['serve']), want: /--board-name <name> is required: the board server command names no --board-channel/ },
      { name: 'an entry for another name', args: ['--board-name', 'n'], entry: stdio('hylla', ['serve', '--board-channel', 'm']), want: /claims --board-channel m but --board-name is n/ },
      { name: 'a disabled entry', args: ['--board-name', 'n'], entry: { ...stdio('hylla', []), enabled: false }, want: /enabled = false/ },
      { name: 'an http entry', args: ['--board-name', 'n'], entry: { name: 'hylla_board', enabled: true, transport: { type: 'streamable_http', url: 'http://127.0.0.1:1/mcp' } }, want: /streamable_http server; the launcher can only wrap a stdio command/ },
    ]) {
      const r = await fake(c.args, c.entry);
      assert.equal(r.code, 2, c.name + ': ' + r.err);
      assert.match(r.err, c.want, c.name);
      assert.doesNotMatch(r.err, /delivered/, c.name);
    }

    // The stock codex, in a CODEX_HOME made here: the launcher wraps the
    // person's [mcp_servers.hylla_board] entry. Only command and args change, and
    // the entry's own command runs behind the tee.
    const ch = join(root, 'codex-home');
    mkdirSync(ch);
    const gate = ['lagom-gate', 'refire', '--record', '/fixture/mint.json', '--sha256', 'abc123', '--', 'hylla', 'serve', '--board-channel', 'codex-trial'];
    writeFileSync(join(ch, 'config.toml'), [
      '[mcp_servers.hylla_board]', 'command = "hylla"', 'args = ' + JSON.stringify(gate), 'cwd = "/fixture/cwd"',
      'tool_timeout_sec = 1', 'startup_timeout_sec = 45', 'env_vars = ["FIXTURE_FROM_TABLE"]', 'enabled_tools = ["hylla_card_get", "hylla_card_ack"]',
      '[mcp_servers.hylla_board.env]', 'FIXTURE_KEY = "x"', '',
    ].join('\n'));
    const stock = { HOME: ch, CODEX_HOME: ch, PATH: '/opt/homebrew/bin:/usr/bin:/bin' };
    const plain = JSON.parse(execFileSync(CODEX, ['mcp', 'get', 'hylla_board', '--json'], { env: stock, encoding: 'utf8' }));
    const printed = await new Promise((resolve) => {
      const p = spawn(process.execPath, [join(HERE, 'launch.mjs'), '--print-entry', '--codex', CODEX, '--mcp-env', 'FIXTURE_PASS'], { cwd: root, env: { ...stock, TMPDIR: root + '/', FIXTURE_PASS: 'v' }, stdio: ['ignore', 'pipe', 'pipe'] });
      let out = '', err = '';
      p.stdout.on('data', (c) => { out += c; });
      p.stderr.on('data', (c) => { err += c; });
      p.on('close', (code) => resolve({ code, out, err }));
    });
    assert.equal(printed.code, 0, printed.err);
    const got = JSON.parse(printed.out);
    assert.equal(got.transport.command, process.execPath);
    const at = got.transport.args.indexOf('--');
    assert.deepEqual(got.transport.args.slice(0, 2), [join(HERE, 'mcp-tee.mjs'), '--relay']);
    assert.deepEqual(got.transport.args.slice(3, at), ['--recipient', 'codex-trial'], 'the name comes from the entry');
    assert.deepEqual(got.transport.args.slice(at + 1), ['hylla', ...gate], 'the tee sits in front of the entry\'s own command');
    assert.deepEqual(got.transport.env_vars, ['FIXTURE_FROM_TABLE', 'FIXTURE_PASS'], 'env_vars keeps the entry\'s names and adds --mcp-env');
    for (const k of ['env', 'cwd']) assert.deepEqual(got.transport[k], plain.transport[k], k);
    assert.deepEqual(got.transport.env, { FIXTURE_KEY: 'x' });
    assert.equal(got.transport.cwd, '/fixture/cwd');
    const { transport: _a, ...restGot } = got, { transport: _b, ...restPlain } = plain;
    assert.deepEqual(restGot, restPlain, 'timeouts, tool filters and every other key stay');
    assert.equal(got.tool_timeout_sec, 1);
    assert.equal(got.startup_timeout_sec, 45);
    assert.deepEqual(got.enabled_tools, ['hylla_card_get', 'hylla_card_ack']);
    // A config option after -- reaches `codex mcp get` too, so the entry it prints is the one the TUI's config makes.
    const withCfg = await new Promise((resolve) => {
      const p = spawn(process.execPath, [join(HERE, 'launch.mjs'), '--print-entry', '--codex', CODEX, '--', '-c', 'mcp_servers.hylla_board.tool_timeout_sec=7', '--config=mcp_servers.hylla_board.cwd="/fixture/other"'], { cwd: root, env: { ...stock, TMPDIR: root + '/' }, stdio: ['ignore', 'pipe', 'pipe'] });
      let out = '', err = '';
      p.stdout.on('data', (c) => { out += c; });
      p.stderr.on('data', (c) => { err += c; });
      p.on('close', (code) => resolve({ code, out, err }));
    });
    assert.equal(withCfg.code, 0, withCfg.err);
    const gotCfg = JSON.parse(withCfg.out);
    assert.equal(gotCfg.tool_timeout_sec, 7);
    assert.equal(gotCfg.transport.cwd, '/fixture/other');
    assert.match(withCfg.err, /app-server and TUI: \S*codex \(\d+\.\d+\.\d+/, 'it names the program and its version');
    assert.deepEqual(readdirSync(root).filter((n) => n.startsWith('cxb-')), [], 'the private folder is removed');
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});


test('the codex program is the newest of PATH and the daemon releases, unless --codex names one', { timeout: 30000 }, async () => {
  const { pickCodex, compareVersions, parseVersion } = await import('./codex-pick.mjs');
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'cxb-p-')));
  try {
    const stand = (rel, out) => { const f = join(root, rel); mkdirSync(join(f, '..'), { recursive: true }); writeFileSync(f, '#!/bin/sh\necho ' + JSON.stringify(out) + '\n', { mode: 0o700 }); return f; };
    const rel = (home, v) => join(home, 'packages', 'app-server-daemon', 'releases', v + '-aarch64-apple-darwin', 'codex');
    let n = 0;
    const world = ({ path, releases = [], broken = [] }) => {
      const at = 'w' + (++n), home = join(root, at, 'home');
      const pathDir = join(root, at, 'bin');
      mkdirSync(pathDir, { recursive: true }); mkdirSync(home, { recursive: true });
      if (path) stand(join(at, 'bin', 'codex'), 'codex-cli ' + path);
      for (const v of releases) stand(join(at, 'home', 'packages', 'app-server-daemon', 'releases', v + '-aarch64-apple-darwin', 'codex'), 'codex-cli ' + v);
      for (const v of broken) stand(join(at, 'home', 'packages', 'app-server-daemon', 'releases', v + '-aarch64-apple-darwin', 'codex'), 'not a version');
      return { home, pathEnv: pathDir + ':/usr/bin:/bin', onPath: join(pathDir, 'codex') };
    };
    for (const c of [
      { name: 'a daemon release newer than PATH', w: { path: '0.173.0', releases: ['0.172.0', '0.174.0'] }, want: (w) => rel(w.home, '0.174.0'), version: '0.174.0' },
      { name: 'PATH newer than every release', w: { path: '0.175.0', releases: ['0.174.0'] }, want: (w) => w.onPath, version: '0.175.0' },
      { name: 'a tie goes to PATH', w: { path: '0.174.0', releases: ['0.174.0'] }, want: (w) => w.onPath, version: '0.174.0' },
      { name: 'no codex on PATH', w: { releases: ['0.174.0'] }, want: (w) => rel(w.home, '0.174.0'), version: '0.174.0' },
      { name: 'no daemon releases', w: { path: '0.173.0' }, want: (w) => w.onPath, version: '0.173.0' },
      { name: 'a release beats its own pre-release', w: { path: '0.174.0-alpha.2', releases: ['0.174.0'] }, want: (w) => rel(w.home, '0.174.0'), version: '0.174.0' },
      { name: 'a release with no version is skipped', w: { path: '0.173.0', broken: ['0.180.0'] }, want: (w) => w.onPath, version: '0.173.0' },
      { name: 'nothing found', w: {}, error: /no codex program found/ },
    ]) {
      const w = world(c.w);
      const got = await pickCodex({ pathEnv: w.pathEnv, codexHome: w.home });
      if (c.error) { assert.match(got.error ?? '', c.error, c.name); continue; }
      assert.equal(got.bin, c.want(w), c.name);
      assert.equal(got.version.text, c.version, c.name);
      assert.equal(got.olderThanDaemon, false, c.name);
    }
    // --codex wins, and an older one is flagged against the newest release.
    const w = world({ path: '0.175.0', releases: ['0.174.0'] });
    const given = stand('given/codex', 'codex-cli 0.170.0');
    const got = await pickCodex({ explicit: given, pathEnv: w.pathEnv, codexHome: w.home });
    assert.equal(got.bin, given);
    assert.equal(got.olderThanDaemon, true);
    assert.equal(got.newestDaemon.version.text, '0.174.0');
    assert.ok(compareVersions(parseVersion('0.174.10'), parseVersion('0.174.9')) > 0, 'numbers compare as numbers');
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test('launch.mjs runs the picked codex for all three, passes config options to each, and a ^C in its group leaves the app-server up', { timeout: 60000 }, async () => {
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'cxb-g-')));
  const pathDir = join(root, 'bin'), home = join(root, 'codex-home');
  const newest = join(home, 'packages', 'app-server-daemon', 'releases', '0.174.0-aarch64-apple-darwin', 'codex');
  writeFakeCodex(join(pathDir, 'codex'), root, '0.173.0');
  writeFakeCodex(newest, root, '0.174.0');
  let p, serverPid;
  const gone = (pid) => { try { process.kill(pid, 0); return false; } catch { return true; } };
  const pgid = (pid) => Number(execFileSync('/bin/ps', ['-o', 'pgid=', '-p', String(pid)], { encoding: 'utf8' }).trim());
  try {
    const cfg = ['-c', 'model="fixture"', '--config=features.x=true', '--enable=feat1', '--disable', 'feat2'];
    p = spawn(process.execPath, [join(HERE, 'launch.mjs'), '--board-name=m', '--alias=n', '--serve-json', '["hylla","serve","--board-channel=n"]', '--', ...cfg, '-m', 'some-model', 'first prompt'],
      { cwd: root, env: { PATH: pathDir + ':/usr/bin:/bin', TMPDIR: root + '/', CODEX_HOME: home, HOME: root, FAKE_LISTEN: '1' }, stdio: ['ignore', 'pipe', 'pipe'], detached: true });
    let err = '';
    p.stderr.on('data', (c) => { err += c; });
    const closed = new Promise((r) => p.on('close', (code, signal) => r({ code, signal })));
    await waitFor(() => existsSync(join(root, 'tui.pid')), 15000, 'the TUI stand-in; stderr: ' + err);
    assert.ok(err.includes('codex-board: app-server and TUI: ' + newest + ' (0.174.0, daemon release)'), err);
    assert.ok(err.includes('also found: ' + join(pathDir, 'codex') + ' (0.173.0, PATH)'), err);
    const runs = readFileSync(join(root, 'argv.log'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
    assert.deepEqual([...new Set(runs.map((r) => r.bin))], [newest], 'mcp get, the app-server and the TUI all run the picked program');
    const mcp = runs.filter((r) => r.mode === 'mcp');
    assert.equal(mcp.length, 2);
    for (const r of mcp) assert.deepEqual(r.a.slice(0, cfg.length), cfg, 'codex mcp get gets the config options first');
    const server = runs.find((r) => r.mode === 'app-server');
    assert.deepEqual(server.a.slice(0, 1 + cfg.length), ['app-server', ...cfg], 'the app-server gets the config options');
    const tui = runs.find((r) => r.mode === 'tui');
    assert.deepEqual(tui.a.slice(2), [...cfg, '-m', 'some-model', 'first prompt'], 'the TUI gets every codex argument as written');
    serverPid = Number(readFileSync(join(root, 'app-server.pid'), 'utf8'));
    const tuiPid = Number(readFileSync(join(root, 'tui.pid'), 'utf8'));
    assert.notEqual(pgid(serverPid), pgid(p.pid), 'the app-server has its own process group');
    assert.equal(pgid(tuiPid), pgid(p.pid), 'the TUI stays in the terminal\'s group');
    // ^C in the terminal: SIGINT to the launcher's whole group.
    process.kill(-p.pid, 'SIGINT');
    await sleep(1000);
    assert.ok(!gone(serverPid), 'the app-server stand-in still runs after the ^C');
    assert.ok(!gone(tuiPid) && !gone(p.pid), 'the TUI and the launcher still run');
    // Quit: the launcher stops the app-server's group and removes its folder.
    p.kill('SIGTERM');
    const end = await Promise.race([closed, sleep(15000).then(() => 'timeout')]);
    assert.notEqual(end, 'timeout', err);
    await waitFor(() => gone(serverPid), 8000, 'the app-server stand-in to stop');
    assert.deepEqual(readdirSync(root).filter((x) => x.startsWith('cxb-')), [], 'the private folder is removed');
  } finally {
    if (p && p.exitCode === null && p.signalCode === null) { try { process.kill(-p.pid, 'SIGKILL'); } catch {} }
    if (serverPid && !gone(serverPid)) { try { process.kill(serverPid, 'SIGKILL'); } catch {} }
    rmSync(root, { recursive: true, force: true });
  }
});

// The tee against a real `hylla serve --board-channel`, on a data folder and
// HOME made for this test: never the real board. The program is HYLLA_BIN when
// set (a lane's own build), else `hylla` on PATH; the test names it in its output.
const HYLLA = process.env.HYLLA_BIN || (process.env.PATH ?? '').split(':').filter(Boolean).map((d) => join(d, 'hylla')).find((p) => existsSync(p));

// Each process by pid, with its start time, so a reused pid is never taken for it.
function processTable() {
  const rows = new Map();
  for (const l of execFileSync('/bin/ps', ['-axo', 'pid=,ppid=,lstart='], { encoding: 'utf8' }).trim().split('\n')) {
    const m = /^\s*(\d+)\s+(\d+)\s+(.*\S)\s*$/.exec(l);
    if (m) rows.set(Number(m[1]), { ppid: Number(m[2]), start: m[3] });
  }
  return rows;
}
// Every process under the given ones: a map of pid to start time.
function descendants(roots) {
  const rows = processTable(), kids = new Map(), out = new Map();
  for (const [pid, r] of rows) { if (!kids.has(r.ppid)) kids.set(r.ppid, []); kids.get(r.ppid).push(pid); }
  const todo = [...roots];
  while (todo.length) { const p = todo.pop(); for (const k of kids.get(p) ?? []) if (!out.has(k)) { out.set(k, rows.get(k).start); todo.push(k); } }
  return out;
}
// The ones of these (pid to start time) still running as the same process.
const stillRunning = (procs) => { const rows = processTable(); return [...procs].filter(([pid, start]) => start !== undefined && rows.get(pid)?.start === start).map(([pid]) => pid); };

test('mcp-tee reads back a card and a comment from a real hylla serve on a disposable board', { timeout: 90000, skip: !HYLLA && 'no HYLLA_BIN and no hylla on PATH' }, async (t) => {
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'cxb-h-')));
  const data = join(root, 'data'), home = join(root, 'home');
  mkdirSync(data); mkdirSync(home);
  const env = { HOME: home, HYLLA_DATA_DIR: data, PATH: '/usr/bin:/bin', TMPDIR: root + '/' };
  t.diagnostic('hylla: ' + HYLLA + ' (' + execFileSync(HYLLA, ['--version'], { encoding: 'utf8', env: { PATH: '/usr/bin:/bin' } }).trim() + ')');
  const events = [];
  // The processes this test started, and every process seen under them while they ran.
  const started = new Map(), seen = new Map();
  const watch = () => { for (const [p, s] of descendants(stillRunning(started))) seen.set(p, s); };
  const watcher = setInterval(watch, 200);
  const evServer = net.createServer((sock) => createLines(sock, (l) => events.push(JSON.parse(l).event)));
  await new Promise((r) => evServer.listen(join(root, 'ev.sock'), r));
  const mcp = (cmd) => {
    const p = spawn(cmd[0], cmd.slice(1), { env, stdio: ['pipe', 'pipe', 'pipe'] });
    const pending = new Map(); let n = 0, buf = '', err = '';
    p.stdout.on('data', (c) => { buf += c; let at; while ((at = buf.indexOf('\n')) >= 0) { const m = JSON.parse(buf.slice(0, at)); buf = buf.slice(at + 1); if (m.id != null && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); } } });
    p.stderr.on('data', (c) => { err = (err + c).slice(-4000); });
    started.set(p.pid, processTable().get(p.pid)?.start); watch();
    const closed = new Promise((r) => p.on('close', r));
    const req = (method, params) => new Promise((res, rej) => { const id = ++n; pending.set(id, res); p.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n'); setTimeout(() => rej(new Error(method + ' got no reply; stderr: ' + err)), 20000).unref(); });
    const tool = async (name, args) => { const r = await req('tools/call', { name, arguments: args }); assert.ok(!r.error && !r.result?.isError, name + ': ' + JSON.stringify(r)); return r.result.structuredContent; };
    return { p, req, tool, closed, start: async () => { await req('initialize', { protocolVersion: '2025-06-18', capabilities: { experimental: { 'claude/channel': {} } }, clientInfo: { name: 'relay-test', version: '0' } }); p.stdin.write(JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' }) + '\n'); } };
  };
  let a, b;
  try {
    execFileSync(HYLLA, ['settings', 'set', 'board.channel', '{"poll_interval_ms":300}'], { env, stdio: 'ignore' });
    a = mcp([process.execPath, join(HERE, 'mcp-tee.mjs'), '--relay', join(root, 'ev.sock'), '--recipient', 'relay-a', '--', HYLLA, 'serve', '--board-channel', 'relay-a']);
    // One serve at a time: when two start together, one can fail to open the board name
    // lock with ENOENT (openat with O_CREAT racing on macOS), a hylla fault in
    // hold_names_changing. initialize is answered only once the serve holds its name.
    await a.start();
    b = mcp([HYLLA, 'serve', '--board-channel', 'relay-b']);
    await b.start();
    await sleep(1000);
    const card = await b.tool('hylla_card_create', { author: 'relay-b', column: 'backlog', title: 'Relay card', body: 'Card text.', to: ['relay-a'] });
    await waitFor(() => events.length === 1, 20000, 'the card event');
    assert.deepEqual(events[0], { kind: 'card', cardId: card.card_id, itemId: card.node_id, author: 'relay-b', to: ['relay-a'], text: 'Card text.', title: 'Relay card' });
    const comment = await b.tool('hylla_card_comment', { card_key: card.card_id, author: 'relay-b', body: 'Line one.\n"Two" λ.', to: ['relay-a'] });
    await waitFor(() => events.length === 2, 20000, 'the comment event');
    assert.deepEqual(events[1], { kind: 'comment', cardId: card.card_id, itemId: comment.node_id, author: 'relay-b', to: ['relay-a'], text: 'Line one.\n"Two" λ.' });
    watch();
  } finally {
    for (const c of [a, b]) if (c) { c.p.stdin.end(); await Promise.race([c.closed, sleep(8000)]); if (c.p.exitCode === null && c.p.signalCode === null) c.p.kill('SIGKILL'); }
    clearInterval(watcher);
    await new Promise((r) => evServer.close(r));
    // Nothing this test started may outlive it: not a child, not a daemon a serve
    // started under them, and nothing holding a file in its folders.
    const all = new Map([...started, ...seen]);
    const end = Date.now() + 5000;
    while (stillRunning(all).length && Date.now() < end) await sleep(100);
    // A process holding a file under the test's own new folder was started by the test.
    let holders = [];
    try { holders = execFileSync('/usr/sbin/lsof', ['-t', '+D', root], { encoding: 'utf8' }).trim().split('\n').filter(Boolean).map(Number); } catch { holders = []; }
    const left = [...new Set([...stillRunning(all), ...holders])].filter((p) => p !== process.pid);
    for (const p of left) { try { process.kill(p, 'SIGKILL'); } catch {} }
    rmSync(root, { recursive: true, force: true });
    t.diagnostic('processes started under the test: ' + (started.size + seen.size) + '; left after it: ' + left.length);
    assert.deepEqual(left, [], 'processes the test started are still running');
  }
});
