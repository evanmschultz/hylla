// Download playwright-core tarballs, verify sha512 vs lock/registry, extract browsers.json + download-host/checksum code.
import fs from 'node:fs';
import crypto from 'node:crypto';
import zlib from 'node:zlib';
const OUT = '/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/pbfe/pw';
fs.mkdirSync(OUT, { recursive: true });
const pm = JSON.parse(fs.readFileSync(OUT + '/../npm/playwright-core.json', 'utf8'));
const LOCK161 = 'sha512-h7Qlt6m4REp25qvIdvbDtVmD4LqVXfpRxhORv9L0jzETM05p4fuPJ3dKyuSXQxDSbXnmS79HAgi9589lGSpLkg==';
function untar(buf) { // minimal ustar reader
  const files = {}; let off = 0;
  while (off + 512 <= buf.length) {
    const h = buf.subarray(off, off + 512); if (h.every((b) => b === 0)) break;
    const name = (h.subarray(345, 500).toString().replace(/\0.*$/s, '') ? h.subarray(345, 500).toString().replace(/\0.*$/s, '') + '/' : '') + h.subarray(0, 100).toString().replace(/\0.*$/s, '');
    const size = parseInt(h.subarray(124, 136).toString().replace(/\0.*$/s, '').trim(), 8) || 0;
    files[name] = buf.subarray(off + 512, off + 512 + size); off += 512 + Math.ceil(size / 512) * 512;
  }
  return files;
}
for (const v of ['1.61.1', '1.63.0']) {
  const url = `https://registry.npmjs.org/playwright-core/-/playwright-core-${v}.tgz`;
  const buf = Buffer.from(await (await fetch(url, { signal: AbortSignal.timeout(120000) })).arrayBuffer());
  const integ = 'sha512-' + crypto.createHash('sha512').update(buf).digest('base64');
  console.log(v, url, 'computed', integ, 'registry-match', integ === pm.versions[v].dist.integrity, 'lock-match', v === '1.61.1' ? integ === LOCK161 : 'n/a', 'published', pm.time[v]);
  const files = untar(zlib.gunzipSync(buf));
  fs.writeFileSync(`${OUT}/browsers-${v}.json`, files['package/browsers.json']);
  console.log(files['package/browsers.json'].toString());
  const hits = Object.keys(files).filter((f) => /registry\/(index|oopDownloadBrowserMain|browserFetcher)\.js$/.test(f) || /server\/registry\//.test(f));
  console.log('registry files', hits.join(' '));
  for (const f of hits) fs.writeFileSync(`${OUT}/${v}-${f.replace(/\//g, '_')}`, files[f]);
}
