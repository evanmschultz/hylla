// Search playwright-core 1.61.1 tarball contents for download hosts and integrity checks around browser downloads.
import fs from 'node:fs';
import zlib from 'node:zlib';
const OUT = '/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/pbfe/pw';
const v = process.argv[2] || '1.61.1';
const buf = Buffer.from(await (await fetch(`https://registry.npmjs.org/playwright-core/-/playwright-core-${v}.tgz`)).arrayBuffer());
const tar = zlib.gunzipSync(buf); let off = 0; const files = {};
let longName = null;
while (off + 512 <= tar.length) {
  const h = tar.subarray(off, off + 512); if (h.every((b) => b === 0)) break;
  const size = parseInt(h.subarray(124, 136).toString().replace(/\0.*$/s, '').trim(), 8) || 0;
  const type = String.fromCharCode(h[156]);
  const prefix = h.subarray(345, 500).toString().replace(/\0.*$/s, '');
  let name = (prefix ? prefix + '/' : '') + h.subarray(0, 100).toString().replace(/\0.*$/s, '');
  const body = tar.subarray(off + 512, off + 512 + size);
  if (type === 'x') { const m = body.toString().match(/path=([^\n]+)/); longName = m ? m[1] : null; }
  else if (type === 'L') longName = body.toString().replace(/\0.*$/s, '');
  else { if (longName) { name = longName; longName = null; } files[name] = body; }
  off += 512 + Math.ceil(size / 512) * 512;
}
console.log('file count', Object.keys(files).length);
const pats = [/cdn\.playwright\.dev[^'"`]*/g, /playwright\.download\.prss\.microsoft\.com[^'"`]*/g, /PLAYWRIGHT_DOWNLOAD_HOST/g, /sha256|sha512|checksum|integrity/gi];
for (const [f, b] of Object.entries(files)) {
  if (!/\.js$/.test(f)) continue;
  const s = b.toString();
  const found = pats.map((p) => [...new Set(s.match(p) || [])].slice(0, 8));
  if (found[0].length || found[1].length || found[2].length) {
    console.log('==', f, JSON.stringify(found));
    fs.writeFileSync(`${OUT}/${v}-src-${f.replace(/\//g, '_')}`, b);
  }
}
