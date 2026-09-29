import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { type Cert, certList, devSubject, identityList, makeCert, stubKeychain } from "./keychainFixture";

const script = join(dirname(fileURLToPath(import.meta.url)), "apple-team.sh");

const TEAM_A = "ZZTEAMAAA1";
const TEAM_B = "ZZTEAMBBB2";

let dir: string;
let a1: Cert;
let a2: Cert;
let b: Cert;
let lowerOu: Cert;
let distribution: Cert;
beforeAll(() => {
  dir = mkdtempSync(join(tmpdir(), "apple-team-certs-"));
  a1 = makeCert(dir, "a1", devSubject(TEAM_A));
  a2 = makeCert(dir, "a2", devSubject(TEAM_A, "ZZPERSON02"));
  b = makeCert(dir, "b", devSubject(TEAM_B));
  lowerOu = makeCert(dir, "lower", devSubject("zzteamlow1"));
  distribution = makeCert(dir, "dist", devSubject(TEAM_B).replace("Apple Development", "Apple Distribution"));
}, 60_000);

const stubs: string[] = [];
afterAll(() => {
  for (const d of [dir, ...stubs]) rmSync(d, { recursive: true, force: true });
});

const dev = (c: Cert, person = "ZZPERSON01") => ({ sha1: c.sha1, label: `Apple Development: Test Person (${person})` });

/** Run the real script against a stub keychain, with no team in the environment. */
function derive(identities: string, certs: string, env: Record<string, string> = {}) {
  const stub = stubKeychain(identities, certs);
  stubs.push(stub.dir);
  const base = { ...process.env };
  delete base.APPLE_DEVELOPMENT_TEAM;
  const run = spawnSync("bash", [script], {
    encoding: "utf8",
    env: { ...base, PATH: `${stub.bin}:${process.env.PATH}`, ...env },
  });
  return { ...run, stub };
}

describe("apple-team.sh", () => {
  it("prints the Organizational Unit of the one valid Apple Development certificate", () => {
    const run = derive(identityList([dev(a1)]), certList([a1]));
    expect(run.stderr).toBe("");
    expect(run.status).toBe(0);
    expect(run.stdout).toBe(`${TEAM_A}\n`);
  });

  it("takes the team, never the personal id in the certificate's name", () => {
    const run = derive(identityList([dev(a1)]), certList([a1]));
    expect(run.stdout).not.toContain("ZZPERSON01");
  });

  it("uses an explicit APPLE_DEVELOPMENT_TEAM without reading the keychain", () => {
    const run = derive(identityList([dev(a1)]), certList([a1]), { APPLE_DEVELOPMENT_TEAM: TEAM_B });
    expect(run.status).toBe(0);
    expect(run.stdout).toBe(`${TEAM_B}\n`);
    expect(existsSync(join(run.stub.dir, "calls"))).toBe(false);
  });

  it("reads the keychain when APPLE_DEVELOPMENT_TEAM is empty", () => {
    const run = derive(identityList([dev(a1)]), certList([a1]), { APPLE_DEVELOPMENT_TEAM: "" });
    expect(run.stdout).toBe(`${TEAM_A}\n`);
  });

  it("refuses with no valid identity, naming what to sign in to and create", () => {
    const run = derive(identityList([]), certList([a1]));
    expect(run.status).toBe(2);
    expect(run.stdout).toBe("");
    expect(run.stderr).toContain("no valid 'Apple Development' signing certificate");
    expect(run.stderr).toContain("Xcode (Settings > Accounts)");
    expect(run.stderr).toContain("Manage Certificates");
    expect(run.stderr).toContain("APPLE_DEVELOPMENT_TEAM");
  });

  it("ignores a certificate the keychain holds that is not a valid identity", () => {
    // An expired certificate, or one whose key is on another Mac, is still in
    // the keychain but cannot sign.
    const run = derive(identityList([dev(b)]), certList([a1, b]));
    expect(run.stderr).toBe("");
    expect(run.stdout).toBe(`${TEAM_B}\n`);
  });

  it("ignores a valid identity that is not Apple Development", () => {
    const run = derive(
      identityList([{ sha1: distribution.sha1, label: "Apple Distribution: Test Person (ZZPERSON01)" }]),
      certList([distribution]),
    );
    expect(run.status).toBe(2);
    expect(run.stderr).toContain("no valid 'Apple Development' signing certificate");
  });

  it("answers once for two certificates of the same team", () => {
    const run = derive(identityList([dev(a1), dev(a2, "ZZPERSON02")]), certList([a1, a2]));
    expect(run.stderr).toBe("");
    expect(run.stdout).toBe(`${TEAM_A}\n`);
  });

  it("refuses to choose between two teams, and prints neither", () => {
    const run = derive(identityList([dev(a1), dev(b)]), certList([a1, b]));
    expect(run.status).toBe(2);
    expect(run.stdout).toBe("");
    expect(run.stderr).toContain("2 teams");
    expect(run.stderr).toContain("APPLE_DEVELOPMENT_TEAM");
    expect(run.stderr).not.toContain(TEAM_A);
    expect(run.stderr).not.toContain(TEAM_B);
  });

  it("refuses a team field that is not a ten-character team id", () => {
    const run = derive(identityList([dev(lowerOu)]), certList([lowerOu]));
    expect(run.status).toBe(2);
    expect(run.stdout).toBe("");
    expect(run.stderr).toContain("not a ten-character team id");
  });

  it("refuses when a valid identity's certificate is not returned", () => {
    const run = derive(identityList([dev(a1)]), certList([b]));
    expect(run.status).toBe(2);
    expect(run.stderr).toContain("returned no certificate");
  });

  it("refuses when the keychain cannot be read", () => {
    const stub = stubKeychain(identityList([dev(a1)]), certList([a1]));
    stubs.push(stub.dir);
    writeFileSync(join(stub.dir, "identity-exit"), "1");
    const base = { ...process.env };
    delete base.APPLE_DEVELOPMENT_TEAM;
    const run = spawnSync("bash", [script], {
      encoding: "utf8",
      env: { ...base, PATH: `${stub.bin}:${process.env.PATH}` },
    });
    expect(run.status).toBe(2);
    expect(run.stdout).toBe("");
    expect(run.stderr).toContain("find-identity");
    expect(readFileSync(join(stub.dir, "calls"), "utf8")).toContain("find-identity");
  });

  it("refuses with no `security` command at all", () => {
    const base = { ...process.env };
    delete base.APPLE_DEVELOPMENT_TEAM;
    const empty = mkdtempSync(join(tmpdir(), "apple-team-empty-"));
    stubs.push(empty);
    // bash by absolute path, so an empty PATH still starts the script.
    const run = spawnSync("/bin/bash", [script], { encoding: "utf8", env: { ...base, PATH: empty } });
    expect(run.status).toBe(2);
    expect(run.stderr).toContain("no 'security' command");
  });
});
