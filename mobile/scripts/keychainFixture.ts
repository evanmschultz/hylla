import { spawnSync } from "node:child_process";
import { X509Certificate, createHash } from "node:crypto";
import {
  chmodSync,
  copyFileSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll } from "vitest";

/**
 * A stand-in keychain for `apple-team.sh`: a `security` on PATH that answers
 * `find-identity` and `find-certificate` with real certificates made here by
 * the real `openssl`, so the script parses bytes shaped exactly like a Mac's.
 *
 * Team values start with `ZZ`, which the tracked-file guard treats as fake.
 */
export type Cert = { pem: string; sha1: string; sha256: string };

/** A self-signed certificate with the subject fields Apple stamps. */
export function makeCert(dir: string, name: string, subject: string): Cert {
  const key = join(dir, `${name}.key`);
  const out = join(dir, `${name}.pem`);
  const run = spawnSync(
    "openssl",
    ["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", key, "-out", out, "-days", "2", "-subj", subject],
    { encoding: "utf8" },
  );
  if (run.status !== 0) throw new Error(`openssl req: ${run.stderr}`);
  const pem = readFileSync(out, "utf8");
  const der = new X509Certificate(pem).raw;
  const hex = (alg: string) => createHash(alg).update(der).digest("hex").toUpperCase();
  return { pem, sha1: hex("sha1"), sha256: hex("sha256") };
}

/** `Apple Development` subject, laid out the way Apple issues it. */
export const devSubject = (team: string, person = "ZZPERSON01") =>
  `/UID=ZZUSERID01/CN=Apple Development: Test Person (${person})/OU=${team}/O=Test Person/C=US`;

/** What `security find-identity -v -p codesigning` prints for these valid identities. */
export function identityList(ids: { sha1: string; label: string }[]): string {
  const rows = ids.map((id, i) => `  ${i + 1}) ${id.sha1} "${id.label}"`);
  return `${[...rows, `     ${ids.length} valid identities found`].join("\n")}\n`;
}

/** What `security find-certificate -a -Z -c ... -p` prints for these certificates. */
export function certList(certs: Cert[]): string {
  return certs.map((c) => `SHA-256 hash: ${c.sha256}\nSHA-1 hash: ${c.sha1}\n${c.pem}`).join("");
}

/**
 * The one executable copy of stub-tools.sh a test file runs, made on first use.
 *
 * One per test file, linked to by every stub, because macOS charges the first
 * exec of each newly created executable file: a stub written per test paid
 * that on every test (stub-tools.sh has the numbers). A copy, because the
 * tracked file carries no executable bit and a test must not change its mode.
 */
let stubTools: string | undefined;
afterAll(() => {
  if (stubTools !== undefined) rmSync(dirname(stubTools), { recursive: true, force: true });
  stubTools = undefined;
});

/** Puts a stand-in for the tool `name` in `dir`, creating `dir` if need be. */
export function linkStubTool(dir: string, name: "security" | "codesign" | "xcrun" | "tauri" | "xcodebuild" | "sleep") {
  if (stubTools === undefined) {
    stubTools = join(mkdtempSync(join(tmpdir(), "stub-tools-")), "stub-tools.sh");
    copyFileSync(join(dirname(fileURLToPath(import.meta.url)), "stub-tools.sh"), stubTools);
    chmodSync(stubTools, 0o755);
  }
  mkdirSync(dir, { recursive: true });
  symlinkSync(stubTools, join(dir, name));
}

/**
 * A bin dir holding the stub `security`. It logs every call to `calls`, and
 * answers from the files `identities` and `certs`, exiting with the number in
 * `identity-exit` when that file exists.
 */
export function stubKeychain(identities: string, certs: string): { bin: string; dir: string } {
  const dir = mkdtempSync(join(tmpdir(), "apple-team-"));
  const bin = join(dir, "bin");
  writeFileSync(join(dir, "identities"), identities);
  writeFileSync(join(dir, "certs"), certs);
  linkStubTool(bin, "security");
  return { bin, dir };
}
