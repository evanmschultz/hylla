export const alive = (child) => child && child.exitCode === null && child.signalCode === null;

async function closedWithin(closed, ms) {
  let timer;
  try {
    return await Promise.race([closed.then(() => true), new Promise((resolve) => {
      timer = setTimeout(() => resolve(false), ms);
    })]);
  } finally { clearTimeout(timer); }
}

export async function stopServer(server, closed, graceMs = 5000) {
  if (!alive(server)) return null;
  server.kill('SIGTERM');
  if (await closedWithin(closed, graceMs) || !alive(server)) return null;
  server.kill('SIGKILL');
  const ended = await closedWithin(closed, graceMs);
  return 'app-server did not stop after SIGTERM; ' + (ended ? 'ended with SIGKILL' : 'exit not confirmed after SIGKILL');
}
