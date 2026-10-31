import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { lstatSync, readFileSync, realpathSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

// Only the parent may launch or stop the app. This phase never opens a database.
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../..");
const job = process.env.HYLLA_READINESS_JOB;
const state = process.env.HYLLA_READINESS_STATE;
assert.equal(job, "searchmodes", "only the owned readiness job is allowed");
assert.ok(state === "missing" || state === "malformed", "prepare missing or malformed only");
const guard = `
import json, os, sys
sys.path.insert(0, '.claude/tools')
import lanes, lanetest, reap
job = sys.argv[1]
lanetest.check_job(job)
root = reap._root(None)
if os.path.realpath(root) != root:
    raise RuntimeError('scratch root must be canonical')
data = lanes._lane_data(job, root)
testdir = lanetest.testdir(job, root)
if data != os.path.join(root, 'hylla-lanetest-searchmodes', 'data'):
    raise RuntimeError('wrong readiness data path')
for rec in lanetest.records(testdir):
    if rec.get('role') == 'app' and lanetest.identity(rec['pid']) is not None:
        raise RuntimeError('app pid still exists; parent must stop it first')
text = reap.lsof_snapshot()
if text is None:
    raise RuntimeError('cannot prove no holders; refusing preparation')
holders = lanetest._holders(text, testdir)
if holders:
    raise RuntimeError(f'parent must stop all job holders first: {sorted(holders)}')
print(json.dumps({'scratch_root': root, 'data': data}))
`;
function stoppedData() {
  return JSON.parse(execFileSync("python3", ["-B", "-c", guard, job], {
    cwd: root, encoding: "utf8", timeout: 30_000,
  }));
}
const approved = stoppedData();
const { data } = approved;
assert.equal(realpathSync(data), data, "data must be its canonical owned path");
function ownedFile(name, required = true) {
  const file = path.join(data, name);
  let stat;
  try { stat = lstatSync(file); }
  catch (error) {
    if (!required && error.code === "ENOENT") return;
    throw error;
  }
  assert.ok(stat.isFile() && !stat.isSymbolicLink() && stat.nlink === 1,
    `${file}: expected a single-link regular fixture file`);
  assert.equal(realpathSync(file), file, `${file}: symlink ancestor`);
  return file;
}
const marker = ownedFile("readiness-fixture.json");
assert.deepEqual(JSON.parse(readFileSync(marker, "utf8")), {
  job, model: "embed_readiness", card: "readinesskestrel", state,
});
ownedFile("settings.db");
ownedFile("settings.db-wal", false);
ownedFile("settings.db-shm", false);
ownedFile("settings.db-journal", false);
assert.deepEqual(stoppedData(), approved);
console.log(JSON.stringify({ ...approved, job, state, preflight_only: true }));
