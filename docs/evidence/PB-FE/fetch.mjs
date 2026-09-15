// Fetch npm packuments for every package name in app/pnpm-lock.yaml. Cache only; no analysis.
import fs from 'node:fs';
import path from 'node:path';
const APP = '/Users/evanschultz/Developer/hylla/hylla/main/app';
const OUT = '/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/pbfe';
const YAML = (await import(APP + '/node_modules/.pnpm/yaml@2.9.0/node_modules/yaml/dist/index.js')).default;
const lock = YAML.parse(fs.readFileSync(APP + '/pnpm-lock.yaml', 'utf8'));
const splitKey = (k) => { const i = k.lastIndexOf('@'); return [k.slice(0, i), k.slice(i + 1)]; };
const names = new Set(Object.keys(lock.packages).map((k) => splitKey(k)[0]));
const extra = (process.argv[2] || '').split(',').filter(Boolean);
for (const e of extra) names.add(e);
fs.mkdirSync(OUT + '/npm', { recursive: true });
const list = [...names];
let i = 0, fail = [];
async function worker() {
  while (i < list.length) {
    const n = list[i++];
    const f = OUT + '/npm/' + encodeURIComponent(n) + '.json';
    if (fs.existsSync(f)) continue;
    const url = 'https://registry.npmjs.org/' + n.replace('/', '%2F');
    for (let a = 0; a < 3; a++) {
      try {
        const r = await fetch(url, { signal: AbortSignal.timeout(60000) });
        if (!r.ok) throw new Error('HTTP ' + r.status);
        const j = await r.json();
        const slim = { name: j.name, 'dist-tags': j['dist-tags'], time: j.time, license: j.license, fetched_utc: new Date().toISOString(), url,
          versions: Object.fromEntries(Object.entries(j.versions || {}).map(([v, m]) => [v, { deprecated: m.deprecated, dist: { integrity: m.dist?.integrity, shasum: m.dist?.shasum, attestations: m.dist?.attestations ? true : undefined, signatures: (m.dist?.signatures || []).length }, dependencies: m.dependencies, optionalDependencies: m.optionalDependencies, peerDependencies: m.peerDependencies, license: m.license }])) };
        fs.writeFileSync(f, JSON.stringify(slim));
        break;
      } catch (e) { if (a === 2) fail.push(n + ' ' + e.message); }
    }
  }
}
await Promise.all(Array.from({ length: 16 }, worker));
console.log('names', list.length, 'failures', fail.length, JSON.stringify(fail));
