// Exact-once string replacements on the scratchpad evidence file; throws if any target is absent or repeated.
import fs from 'node:fs';
const F = '/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/pbfe/PB-FE_evidence.md';
let s = fs.readFileSync(F, 'utf8');
const reps = [
  ['64 `dependencies` + 45 `devDependencies` = 109 direct', '82 `dependencies` + 27 `devDependencies` = 109 direct (jq length)'],
  ['**Already latest eligible (38)**', '**Already latest eligible (41)**'],
  ['**In-specifier bump available, no major change (47)**', '**Latest eligible is inside the current specifier (50)**'],
  ['- **Specifier-constrained or cross-major — FORK for orchestrator (latest eligible outside current specifier)**:', '- **Latest eligible OUTSIDE the current specifier (18 packages; size-limit pair shares a row) — FORK for orchestrator**:'],
  ['residuals listed §8.', 'residuals listed §10.'],
  ['15 of 17 clear by re-resolving inside existing parent ranges (no manifest change — a lock refresh within ranges); 2 (provider-utils, @vitest/mocker) are CONSTRAINED by exact parent pins and clear only by bumping the directs named above.', '15 of 17 clear by re-resolving inside their existing parent ranges. 2 (@ai-sdk/provider-utils, @vitest/mocker) are CONSTRAINED by EXACT parent pins (`"4.0.30"`, `"4.1.9"`); they clear only when the pinning parents move — and every such parent is a direct (or `ai`→@ai-sdk/gateway) whose CURRENT `^` specifier already admits a fixed version (in-specifier maxima of @ai-sdk/* 3.x/2.x and ai 6.0.281 pin provider-utils 4.0.51; ai 6.0.281 pins @ai-sdk/gateway 3.0.192 which pins provider-utils "4.0.51" (jq); vitest 4.1.11 pins @vitest/mocker "4.1.11" (jq)). BOUNDARY: ai 6.0.281 (2026-09-11T18:55:08Z) and gateway 3.0.192 (2026-09-11T18:55:06Z) are eligible by only ~2h at NOW. So all 17 are clearable by a lock refresh within current specifiers, with no package.json range change; cross-major moves are optional FORKS, not security requirements.'],
];
for (const [a, b] of reps) {
  const n = s.split(a).length - 1;
  if (n !== 1) throw new Error('expected exactly 1 match, got ' + n + ' for: ' + a.slice(0, 60));
  s = s.replace(a, () => b);
}
fs.writeFileSync(F, s);
console.log('applied', reps.length);
