import assert from 'node:assert/strict';
import test from 'node:test';
import { stopServer } from './server-stop.mjs';

for (const [name, alreadyClosed, ignoresTerm, expectedSignals, expectedWarning] of [
  ['already exited', true, false, [], null],
  ['graceful exit', false, false, ['SIGTERM'], null],
  ['ignored graceful stop', false, true, ['SIGTERM', 'SIGKILL'], /app-server.*SIGKILL/],
]) {
  test(name, async () => {
    const signals = [];
    const { promise: closed, resolve } = Promise.withResolvers();
    const server = { exitCode: alreadyClosed ? 0 : null, signalCode: null, kill(signal) {
      signals.push(signal);
      if (!ignoresTerm || signal === 'SIGKILL') { this.signalCode = signal; resolve(); }
      return true;
    } };
    if (alreadyClosed) resolve();
    const warning = await stopServer(server, closed, 5);
    assert.deepEqual(signals, expectedSignals);
    if (expectedWarning) assert.match(warning, expectedWarning);
    else assert.equal(warning, null);
  });
}
