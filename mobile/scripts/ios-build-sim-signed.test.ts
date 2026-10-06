import { spawnSync } from "node:child_process";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";
import { certList, devSubject, identityList, linkStubTool, makeCert, stubKeychain } from "./keychainFixture";

const scripts = dirname(fileURLToPath(import.meta.url));
const mobile = dirname(scripts);
const clear = join(scripts, "ios-clear-sim-output.sh");
const signed = join(scripts, "ios-build-sim-signed.sh");
const testflight = join(scripts, "ios-testflight.sh");
const appleTeam = join(scripts, "apple-team.sh");
const registerShim = join(scripts, "register-devices/xcodebuild");

const json = (path: string) => JSON.parse(readFileSync(path, "utf8"));
const productOf = (conf: string) => json(join(mobile, "src-tauri", conf)).productName as string;

const roots: string[] = [];
afterEach(() => {
  for (const root of roots.splice(0)) rmSync(root, { recursive: true, force: true });
});

/** A build dir shaped like `gen/apple/build` after a dev AND a prod build. */
function buildTree(): string {
  const root = mkdtempSync(join(tmpdir(), "ios-clear-"));
  roots.push(root);
  const file = (rel: string) => {
    mkdirSync(dirname(join(root, rel)), { recursive: true });
    writeFileSync(join(root, rel), "x");
  };
  file("arm64-sim/Hylla Dev.app/Hylla Dev");
  file("arm64-sim/Hylla.app/Hylla");
  file("hylla-mobile_iOS.xcarchive/Products/Applications/Hylla Dev.app/Hylla Dev");
  file("hylla-mobile_iOS.xcarchive/Info.plist");
  file("arm64/Hylla Dev.ipa");
  file("ExportOptions.plist");
  return root;
}

describe("ios-clear-sim-output.sh", () => {
  it("removes only the named product's simulator app and the scheme archive", () => {
    const root = buildTree();
    const run = spawnSync("bash", [clear, root, "Hylla Dev"], { encoding: "utf8" });
    expect(run.stderr).toBe("");
    expect(run.status).toBe(0);
    expect(existsSync(join(root, "arm64-sim/Hylla Dev.app"))).toBe(false);
    expect(existsSync(join(root, "hylla-mobile_iOS.xcarchive"))).toBe(false);
    expect(existsSync(join(root, "arm64-sim/Hylla.app/Hylla"))).toBe(true);
    expect(existsSync(join(root, "arm64/Hylla Dev.ipa"))).toBe(true);
    expect(existsSync(join(root, "ExportOptions.plist"))).toBe(true);
  });

  it("succeeds on a first build where nothing exists yet", () => {
    const root = mkdtempSync(join(tmpdir(), "ios-clear-"));
    roots.push(root);
    const run = spawnSync("bash", [clear, join(root, "build"), "Hylla Dev"], { encoding: "utf8" });
    expect(run.status).toBe(0);
  });

  it.each(["", ".", "..", "a/b", "../Hylla"])("refuses product name %j and removes nothing", (name) => {
    const root = buildTree();
    const run = spawnSync("bash", [clear, root, name], { encoding: "utf8" });
    expect(run.status).toBe(2);
    expect(run.stderr).toContain("product name");
    expect(existsSync(join(root, "arm64-sim/Hylla Dev.app/Hylla Dev"))).toBe(true);
    expect(existsSync(join(root, "hylla-mobile_iOS.xcarchive/Info.plist"))).toBe(true);
  });
});

/**
 * The environment a build sees on a Mac with no signing certificate: no team
 * declared, and a keychain that lists no valid identity.
 */
function noCertificateEnv(team?: string): NodeJS.ProcessEnv {
  const stub = stubKeychain(identityList([]), "");
  roots.push(stub.dir);
  const env: NodeJS.ProcessEnv = { ...process.env, PATH: `${stub.bin}:${process.env.PATH}` };
  if (team === undefined) delete env.APPLE_DEVELOPMENT_TEAM;
  else env.APPLE_DEVELOPMENT_TEAM = team;
  return env;
}

describe("ios-build-sim-signed.sh", () => {
  it("refuses with no team and no signing certificate, before clearing anything", () => {
    const run = spawnSync("bash", [signed, "Hylla Dev"], { encoding: "utf8", env: noCertificateEnv() });
    expect(run.status).toBe(2);
    expect(run.stderr).toContain("no valid 'Apple Development' signing certificate");
    expect(run.stderr).toContain("Manage Certificates");
    expect(run.stderr).toContain("not starting");
    expect(run.stdout).not.toContain("clearing");
  });

  it("treats an empty APPLE_DEVELOPMENT_TEAM as unset", () => {
    const run = spawnSync("bash", [signed, "Hylla Dev"], { encoding: "utf8", env: noCertificateEnv("") });
    expect(run.status).toBe(2);
    expect(run.stderr).toContain("no valid 'Apple Development' signing certificate");
  });

  it("refuses a device build the same way, before tauri runs", () => {
    const run = spawnSync("bash", [signed, "--device"], { encoding: "utf8", env: noCertificateEnv() });
    expect(run.status).toBe(2);
    expect(run.stderr).toContain("no valid 'Apple Development' signing certificate");
    expect(run.stdout).not.toContain("building for a device");
  });
});

/**
 * The script reads the repo it lives in, so a guard is only observable against a
 * repo built for the case. It runs the real bytes: copied into a throwaway repo
 * shaped like this one, it `cd`s to its own parent and resolves that toplevel.
 */
const TEAM = "ZZ9TESTTEAM";
const genRel = "mobile/src-tauri/gen/apple";

const pbxRel = `${genRel}/hylla-mobile.xcodeproj/project.pbxproj`;

/** The build script and the team lookup it calls, as the repo lays them out. */
function copyScripts(root: string) {
  mkdirSync(join(root, "mobile/scripts"), { recursive: true });
  copyFileSync(signed, join(root, "mobile/scripts/ios-build-sim-signed.sh"));
  copyFileSync(testflight, join(root, "mobile/scripts/ios-testflight.sh"));
  copyFileSync(appleTeam, join(root, "mobile/scripts/apple-team.sh"));
  // With the mode the repo gives it: PATH skips a file that cannot execute.
  const shim = join(root, "mobile/scripts/register-devices/xcodebuild");
  mkdirSync(dirname(shim), { recursive: true });
  copyFileSync(registerShim, shim);
  chmodSync(shim, statSync(registerShim).mode & 0o777);
}

/**
 * `tauri: true` adds a stand-in for the tauri build, which writes the id where
 * tauri writes it (stub-tools.sh says what else it does on request).
 */
function fixtureRepo({ tauri = false } = {}): string {
  const root = mkdtempSync(join(tmpdir(), "ios-signed-"));
  roots.push(root);
  const write = (rel: string, body: string) => {
    mkdirSync(dirname(join(root, rel)), { recursive: true });
    writeFileSync(join(root, rel), body);
  };
  write("other.txt", "a tracked file the team id is not in\n");
  write(pbxRel, "generated project\n");
  write(`${genRel}/.gitignore`, "build/\n");
  write("mobile/src-tauri/tauri.conf.json", JSON.stringify({ productName: "Hylla", identifier: "io.hylla.mobile" }));
  copyScripts(root);
  if (tauri) {
    write("mobile/scripts/ios-clear-sim-output.sh", "exit 0\n");
    linkStubTool(join(root, "mobile/node_modules/.bin"), "tauri");
  }
  git(root, "init", "-q", "-b", "main", ".");
  git(root, "add", "-A");
  git(root, "-c", "user.email=t@t.t", "-c", "user.name=t", "commit", "-qm", "init");
  return root;
}

function commitAll(root: string, message: string) {
  git(root, "add", "-A");
  git(root, "-c", "user.email=t@t.t", "-c", "user.name=t", "commit", "-qm", message);
}

/** git grep's own answer, kept out of `git()` because no match exits 1. */
function grepIn(root: string, ...scope: string[]): string {
  return spawnSync("git", ["-C", root, "grep", "-l", "-F", "-e", TEAM, ...scope, "--", "."], {
    encoding: "utf8",
  }).stdout;
}

function git(root: string, ...args: string[]) {
  const run = spawnSync("git", ["-C", root, ...args], { encoding: "utf8" });
  if (run.status !== 0) throw new Error(`git ${args.join(" ")}: ${run.stderr}`);
  return run.stdout;
}

function runIn(root: string, env: NodeJS.ProcessEnv = {}) {
  return spawnSync("bash", [join(root, "mobile/scripts/ios-build-sim-signed.sh"), "Hylla Dev"], {
    encoding: "utf8",
    env: { ...process.env, APPLE_DEVELOPMENT_TEAM: TEAM, ...env },
  });
}

describe("ios-build-sim-signed.sh guards, against a real repo", () => {
  it("starts the build when gen/apple matches HEAD and the id is nowhere", () => {
    const run = runIn(fixtureRepo());
    expect(run.stderr).not.toContain("not starting");
    expect(run.stdout).toContain("clearing previous");
  });

  it("refuses a modified tracked file under gen/apple", () => {
    const root = fixtureRepo();
    writeFileSync(join(root, genRel, "hylla-mobile.xcodeproj/project.pbxproj"), "edited\n");
    const run = runIn(root);
    expect(run.status).toBe(2);
    expect(run.stderr).toContain("not starting");
    expect(run.stderr).toContain(`${genRel}/hylla-mobile.xcodeproj/project.pbxproj`);
    expect(run.stdout).not.toContain("clearing");
  });

  it("offers a remedy per file, never one that rewrites the whole subtree", () => {
    const root = fixtureRepo();
    writeFileSync(join(root, genRel, "hylla-mobile.xcodeproj/project.pbxproj"), "edited\n");
    const run = runIn(root);
    expect(run.stderr).toContain(`git restore --source=HEAD --staged --worktree -- ${pbxRel}`);
    expect(run.stderr).not.toMatch(
      new RegExp(`restore[^\\n]*--\\s+(src-tauri/gen/apple|${genRel})\\s*$`, "m"),
    );
  });

  it("refuses an untracked, non-ignored file under gen/apple", () => {
    const root = fixtureRepo();
    writeFileSync(join(root, genRel, "ExportOptions.plist"), "leftover\n");
    const run = runIn(root);
    expect(run.status).toBe(2);
    expect(run.stderr).toContain("not starting");
    expect(run.stderr).toContain(`rm -- ${genRel}/ExportOptions.plist`);
  });

  it("ignores build output git ignores", () => {
    const root = fixtureRepo();
    mkdirSync(join(root, genRel, "build/arm64-sim"), { recursive: true });
    writeFileSync(join(root, genRel, "build/arm64-sim/app"), "binary\n");
    const run = runIn(root);
    expect(run.stderr).not.toContain("not starting");
  });

  it("refuses when the id is committed at HEAD", () => {
    const root = fixtureRepo();
    writeFileSync(join(root, "other.txt"), `DEVELOPMENT_TEAM = ${TEAM};\n`);
    git(root, "add", "-A");
    git(root, "-c", "user.email=t@t.t", "-c", "user.name=t", "commit", "-qm", "leak");
    const run = runIn(root);
    expect(run.status).toBe(2);
    expect(run.stderr).toContain("committed at HEAD");
  });

  it("fails on exit when the id is left in an untracked file a commit could pick up", () => {
    const root = fixtureRepo();
    writeFileSync(join(root, "leaked.plist"), `DEVELOPMENT_TEAM = ${TEAM};\n`);
    const run = runIn(root);
    expect(run.status).toBe(1);
    expect(run.stderr).toContain("still in the working tree, where a commit could pick it up");
    expect(run.stderr).toContain("leaked.plist");
  });

  it("refuses when the state of gen/apple cannot be read", () => {
    const root = fixtureRepo();
    chmodSync(join(root, ".git/index"), 0o000);
    const run = runIn(root);
    expect(run.status).toBe(2);
    expect(run.stderr).toContain(`cannot read the state of ${genRel.replace("mobile/", "")}`);
    expect(run.stdout).not.toContain("clearing");
  });

  it("clears the id the build staged, not only the copy in the working tree", () => {
    // …and a concurrent actor stages it, which is where a commit reads from.
    const root = fixtureRepo({ tauri: true });
    const run = runIn(root, { TAURI_STAGES: "1" });
    expect(grepIn(root, "--cached")).toBe("");
    expect(grepIn(root, "--untracked")).toBe("");
    expect(git(root, "status", "--porcelain", "--untracked-files=all")).toBe("");
    expect(run.stderr).not.toContain("untracked, so git restore leaves these in place");
  });

  it("fails on exit when the id is staged in the index and nowhere on disk", () => {
    const root = fixtureRepo();
    writeFileSync(join(root, "leaked.plist"), `DEVELOPMENT_TEAM = ${TEAM};\n`);
    git(root, "add", "leaked.plist");
    unlinkSync(join(root, "leaked.plist"));
    const run = runIn(root);
    expect(run.status).toBe(1);
    expect(run.stderr).toContain("staged in the index");
    expect(run.stderr).toContain("leaked.plist");
  });

  it("offers a remedy for a staged rename that keeps both paths' content", () => {
    const root = fixtureRepo();
    writeFileSync(join(root, genRel, "renameme.plist"), "IMPORTANT UNCOMMITTED CONTENT\n");
    commitAll(root, "add");
    git(root, "mv", `${genRel}/renameme.plist`, `${genRel}/renamed.plist`);
    const run = runIn(root);
    expect(run.status).toBe(2);
    expect(run.stderr).not.toContain("->");
    expect(run.stderr).toContain(`git restore --source=HEAD --staged --worktree -- ${genRel}/renameme.plist`);
    expect(run.stderr).toContain(`git rm -f -- ${genRel}/renamed.plist`);
  });

  it("never offers a restore for a staged file HEAD has no copy of", () => {
    const root = fixtureRepo();
    writeFileSync(join(root, genRel, "brandnew.plist"), "IMPORTANT UNCOMMITTED CONTENT\n");
    git(root, "add", `${genRel}/brandnew.plist`);
    const run = runIn(root);
    expect(run.status).toBe(2);
    expect(run.stderr).toContain(`git rm -f -- ${genRel}/brandnew.plist`);
    expect(run.stderr).not.toContain(`--worktree -- ${genRel}/brandnew.plist`);
  });

  it("offers a remedy that runs, on a path needing shell quoting", () => {
    const root = fixtureRepo();
    const name = "café notes.plist";
    writeFileSync(join(root, genRel, name), "leftover\n");
    const run = runIn(root);
    expect(run.status).toBe(2);
    const remedy = run.stderr
      .split("\n")
      .map((line) => line.trim())
      .find((line) => line.startsWith("rm -- "));
    expect(remedy).toBeDefined();
    const follow = spawnSync("bash", ["-c", remedy as string], { cwd: root, encoding: "utf8" });
    expect(follow.stderr).toBe("");
    expect(follow.status).toBe(0);
    expect(existsSync(join(root, genRel, name))).toBe(false);
    expect(runIn(root).stderr).not.toContain("not starting");
  });

  it("offers no remedy at all when git cannot say where a path lives", () => {
    const root = mkdtempSync(join(tmpdir(), "ios-signed-"));
    roots.push(root);
    mkdirSync(join(root, genRel), { recursive: true });
    copyScripts(root);
    writeFileSync(join(root, genRel, "ExportOptions.plist"), "leftover\n");
    git(root, "init", "-q", "-b", "main", ".");
    const run = runIn(root);
    expect(run.status).toBe(2);
    expect(run.stderr).toContain("no remedy offered");
    expect(run.stderr).not.toContain("rm -- ");
    expect(existsSync(join(root, genRel, "ExportOptions.plist"))).toBe(true);
  });

  it("refuses when the id guard cannot read the repo", () => {
    const root = fixtureRepo();
    const blob = git(root, "rev-parse", "HEAD:other.txt").trim();
    unlinkSync(join(root, ".git/objects", blob.slice(0, 2), blob.slice(2)));
    const run = runIn(root);
    expect(run.status).toBe(2);
    expect(run.stderr).toContain("could not read the repo");
    expect(run.stdout).not.toContain("clearing");
  });
});

/**
 * With no team declared, the build asks the (stub) keychain, hands tauri what
 * it found, and still clears every copy tauri wrote.
 */
describe("ios-build-sim-signed.sh with the team read from the keychain", () => {
  const KEYCHAIN_TEAM = "ZZKEYCHN01";

  const runDerived = (...args: string[]) => runDerivedWith({}, ...args);

  function runDerivedWith(extra: NodeJS.ProcessEnv, ...args: string[]) {
    const root = fixtureRepo({ tauri: true });
    // tauri records what it was given here, outside the repo, then stamps the id.
    const seen = mkdtempSync(join(tmpdir(), "ios-signed-seen-"));
    roots.push(seen);
    const certs = mkdtempSync(join(tmpdir(), "ios-signed-cert-"));
    roots.push(certs);
    const cert = makeCert(certs, "dev", devSubject(KEYCHAIN_TEAM));
    const stub = stubKeychain(
      identityList([{ sha1: cert.sha1, label: "Apple Development: Test Person (ZZPERSON01)" }]),
      certList([cert]),
    );
    roots.push(stub.dir);
    // The build's last step verifies the app it made. The stand-in app is an
    // empty dir, so the real codesign would be asked about a bundle that is
    // not one, and the run would end on its refusal instead of the script's.
    linkStubTool(stub.bin, "codesign");
    const env: NodeJS.ProcessEnv = { ...process.env, PATH: `${stub.bin}:${process.env.PATH}`, SEEN: seen };
    delete env.APPLE_DEVELOPMENT_TEAM;
    delete env.CARGO_PROFILE_RELEASE_DEBUG;
    Object.assign(env, extra);
    const run = spawnSync("bash", [join(root, "mobile/scripts/ios-build-sim-signed.sh"), ...args], {
      encoding: "utf8",
      env,
    });
    const read = (dir: string, name: string) =>
      existsSync(join(dir, name)) ? readFileSync(join(dir, name), "utf8") : null;
    return {
      root,
      run,
      team: read(seen, "team"),
      args: read(seen, "args"),
      releaseDebug: read(seen, "release-debug"),
      apiEnv: read(seen, "api-env"),
      codesign: read(stub.dir, "codesign-calls"),
    };
  }

  // With an App Store Connect key in the environment, tauri hands it to
  // xcodebuild and the simulator app fails its signature check.
  it.each([["Hylla Dev"], ["--device"]])("hands tauri no App Store Connect key on a %s build", (arg) => {
    const { run, apiEnv } = runDerivedWith(
      { APPLE_API_KEY: "KEYIDSENTINEL", APPLE_API_ISSUER: "ISSUERSENTINEL", APPLE_API_KEY_PATH: "/nowhere/AuthKey.p8" },
      arg,
    );
    expect(run.status).toBe(0);
    expect(apiEnv).toBe("unset unset unset");
  });

  // A simulator build has no device to register and never reaches the portal.
  it.each([
    [["Hylla Dev", "--register-devices"]],
    [["--register-devices"]],
    [["Hylla Dev", "--config", "src-tauri/tauri.dev.conf.json", "--register-devices"]],
  ])("refuses --register-devices off the device path: %j", (argv) => {
    const { run, args } = runDerived(...argv);
    expect(run.status).toBe(2);
    expect(run.stderr).toContain("--register-devices");
    expect(run.stdout).not.toContain("clearing");
    expect(args).toBeNull();
  });

  it("hands a simulator build the keychain's team, and prints it nowhere", () => {
    const { run, team, codesign, releaseDebug } = runDerived("Hylla Dev");
    expect(team).toBe(KEYCHAIN_TEAM);
    expect(run.stdout + run.stderr).not.toContain(KEYCHAIN_TEAM);
    expect(codesign).toBe("--verify --strict src-tauri/gen/apple/build/arm64-sim/Hylla Dev.app\n");
    expect(run.stdout).toContain("signed src-tauri/gen/apple/build/arm64-sim/Hylla Dev.app");
    expect(run.status).toBe(0);
    // A simulator build is a debug build already, so it needs no profile override.
    expect(releaseDebug).toBe("unset");
  });

  it("runs a device build signed, with the caller's args and no simulator target", () => {
    const { run, team, args, root, releaseDebug } = runDerived("--device", "--config", "src-tauri/tauri.dev.conf.json");
    expect(run.stderr).not.toContain("not starting");
    expect(run.status).toBe(0);
    expect(team).toBe(KEYCHAIN_TEAM);
    // Without debug info in the release profile the Swift runtime's C exports
    // stay local on Xcode 27 and the device build fails at link.
    expect(releaseDebug).toBe("line-tables-only");
    expect(args).toBe("ios build --config src-tauri/tauri.dev.conf.json");
    expect(run.stdout).not.toContain("clearing");
    expect(run.stdout + run.stderr).not.toContain(KEYCHAIN_TEAM);
    // tauri stamped the id into the tracked project; none of it survives.
    expect(spawnSync("git", ["-C", root, "grep", "-l", "-F", "-e", KEYCHAIN_TEAM, "--untracked", "--", "."]).stdout.toString()).toBe("");
    expect(git(root, "status", "--porcelain", "--untracked-files=all")).toBe("");
  });
});

/**
 * The TestFlight upload, run on the real bytes in a fixture repo. tauri, codesign
 * and xcrun are stand-ins: tauri exports a minimal IPA, codesign prints the
 * entitlements a test hands it, and xcrun records the altool call. unzip and
 * plutil are the real tools.
 */
describe("ios-testflight.sh", () => {
  const KEY = "KEYIDSENTINEL";
  const ISSUER = "ISSUERSENTINEL";
  const entitlementsPlist = (aps: string, debuggable: boolean) =>
    `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>application-identifier</key><string>${TEAM}.io.hylla.mobile</string>
<key>aps-environment</key><string>${aps}</string>
<key>get-task-allow</key>${debuggable ? "<true/>" : "<false/>"}
</dict></plist>
`;

  function runUpload(
    opts: {
      env?: NodeJS.ProcessEnv;
      ipaId?: string;
      aps?: string;
      debuggable?: boolean;
      args?: string[];
      staleIpa?: boolean;
    } = {},
  ) {
    const root = fixtureRepo({ tauri: true });
    if (opts.staleIpa) {
      mkdirSync(join(root, genRel, "build/arm64"), { recursive: true });
      writeFileSync(join(root, genRel, "build/arm64/Hylla.ipa"), "an earlier build's export\n");
    }
    const scratch = mkdtempSync(join(tmpdir(), "ios-testflight-"));
    roots.push(scratch);
    const seen = join(scratch, "seen");
    const bin = join(scratch, "bin");
    mkdirSync(seen);
    linkStubTool(bin, "codesign");
    linkStubTool(bin, "xcrun");
    linkStubTool(bin, "xcodebuild");
    const keyPath = join(scratch, "AuthKey_TEST.p8");
    writeFileSync(keyPath, "not a real key\n");
    const ents = join(scratch, "entitlements.plist");
    writeFileSync(ents, entitlementsPlist(opts.aps ?? "production", opts.debuggable ?? false));
    const env: NodeJS.ProcessEnv = {
      ...process.env,
      PATH: `${bin}:${process.env.PATH}`,
      APPLE_DEVELOPMENT_TEAM: TEAM,
      APPLE_API_KEY: KEY,
      APPLE_API_ISSUER: ISSUER,
      APPLE_API_KEY_PATH: keyPath,
      SEEN: seen,
      FAKE_ENTITLEMENTS: ents,
      TAURI_IPA_ID: opts.ipaId ?? "io.hylla.mobile",
      TAURI_RUNS_XCODEBUILD: "1",
    };
    delete env.CARGO_PROFILE_RELEASE_DEBUG;
    delete env.ALTOOL_EXIT;
    for (const [k, v] of Object.entries(opts.env ?? {})) {
      if (v === undefined) delete env[k];
      else env[k] = v;
    }
    const before = Math.floor(Date.now() / 1000);
    const run = spawnSync("bash", [join(root, "mobile/scripts/ios-testflight.sh"), ...(opts.args ?? [])], {
      encoding: "utf8",
      env,
    });
    const after = Math.floor(Date.now() / 1000);
    const read = (name: string) => (existsSync(join(seen, name)) ? readFileSync(join(seen, name), "utf8") : null);
    return {
      root,
      run,
      keyPath,
      before,
      after,
      tauriArgs: read("args"),
      apiEnv: read("api-env"),
      altool: read("altool"),
      xcodebuild: read("xcodebuild"),
      out: run.stdout + run.stderr,
    };
  }

  const ipaRel = "src-tauri/gen/apple/build/arm64/Hylla.ipa";

  it("builds the App Store export with a new build number and uploads it with the API key", () => {
    const r = runUpload();
    expect(r.run.stderr).not.toContain("not starting");
    expect(r.run.status).toBe(0);
    const m = /^ios build --export-method app-store-connect --config \{"bundle":\{"iOS":\{"bundleVersion":"(\d+)"\}\}\}$/.exec(
      r.tauriArgs ?? "",
    );
    expect(m, r.tauriArgs ?? "tauri never ran").not.toBeNull();
    const n = Number(m?.[1]);
    expect(n).toBeGreaterThanOrEqual(r.before);
    expect(n).toBeLessThanOrEqual(r.after);
    // The build signs through the Xcode account; the key is for the upload.
    expect(r.apiEnv).toBe("unset unset unset");
    expect(r.altool).toBe(
      `altool --upload-package ${ipaRel} --api-key ${KEY} --api-issuer ${ISSUER} --p8-file-path ${r.keyPath}`,
    );
    expect(r.out).not.toContain(KEY);
    expect(r.out).not.toContain(ISSUER);
    expect(r.out).not.toContain(TEAM);
    expect(git(r.root, "status", "--porcelain", "--untracked-files=all")).toBe("");
  });

  it.each(["APPLE_API_KEY", "APPLE_API_ISSUER", "APPLE_API_KEY_PATH"])(
    "refuses with %s unset, naming it, before any build",
    (name) => {
      const r = runUpload({ env: { [name]: undefined } });
      expect(r.run.status).toBe(2);
      expect(r.run.stderr).toContain(name);
      expect(r.run.stderr).toContain("not starting");
      expect(r.tauriArgs).toBeNull();
      expect(r.altool).toBeNull();
      expect(r.out).not.toContain(KEY);
      expect(r.out).not.toContain(ISSUER);
    },
  );

  it("treats an empty variable as unset", () => {
    const r = runUpload({ env: { APPLE_API_ISSUER: "" } });
    expect(r.run.status).toBe(2);
    expect(r.run.stderr).toContain("APPLE_API_ISSUER");
    expect(r.tauriArgs).toBeNull();
  });

  it("refuses a key path that names no file, without printing the path", () => {
    const r = runUpload({ env: { APPLE_API_KEY_PATH: "/nowhere/SENTINELPATH.p8" } });
    expect(r.run.status).toBe(2);
    expect(r.run.stderr).toContain("APPLE_API_KEY_PATH does not name a readable file");
    expect(r.out).not.toContain("SENTINELPATH");
    expect(r.tauriArgs).toBeNull();
  });

  it("refuses arguments, so no dev config reaches TestFlight", () => {
    const r = runUpload({ args: ["--config", "src-tauri/tauri.dev.conf.json"] });
    expect(r.run.status).toBe(2);
    expect(r.run.stderr).toContain("takes no arguments");
    expect(r.tauriArgs).toBeNull();
  });

  it("refuses any argument besides --register-devices, alone", () => {
    for (const args of [["--register-devices", "--config", "x.json"], ["--register-devices", "--register-devices"]]) {
      const r = runUpload({ args });
      expect(r.run.status, args.join(" ")).toBe(2);
      expect(r.tauriArgs).toBeNull();
    }
  });

  // Registering a device changes the Apple team, so it happens only when asked.
  it("never lets xcodebuild register a device by default", () => {
    const r = runUpload();
    expect(r.run.status).toBe(0);
    expect(r.xcodebuild).toBe(
      "-downloadPlatform iOS\n-allowProvisioningUpdates -scheme hylla-mobile_iOS -sdk iphoneos archive\n",
    );
  });

  it("lets xcodebuild register the connected device with --register-devices, on portal calls only", () => {
    const r = runUpload({ args: ["--register-devices"] });
    expect(r.run.stderr).not.toContain("not starting");
    expect(r.run.status).toBe(0);
    expect(r.xcodebuild).toBe(
      "-downloadPlatform iOS\n" +
        "-allowProvisioningDeviceRegistration -allowProvisioningUpdates -scheme hylla-mobile_iOS -sdk iphoneos archive\n",
    );
    // The flag is the script's, never tauri's: tauri would reject it.
    expect(r.tauriArgs).not.toContain("register-devices");
    expect(r.tauriArgs).toMatch(/^ios build --export-method app-store-connect --config /);
    expect(r.altool).not.toBeNull();
    expect(r.out).not.toContain(TEAM);
    expect(git(r.root, "status", "--porcelain", "--untracked-files=all")).toBe("");
  });

  it("does not upload a development-push build", () => {
    const r = runUpload({ aps: "development" });
    expect(r.run.status).toBe(1);
    expect(r.run.stderr).toContain("aps-environment is development, not production");
    expect(r.altool).toBeNull();
    expect(r.out).not.toContain(TEAM);
  });

  it("does not upload a debuggable build", () => {
    const r = runUpload({ debuggable: true });
    expect(r.run.status).toBe(1);
    expect(r.run.stderr).toContain("get-task-allow");
    expect(r.altool).toBeNull();
  });

  it("does not upload an app with another bundle id", () => {
    const r = runUpload({ ipaId: "io.hylla.mobile.dev" });
    expect(r.run.status).toBe(1);
    expect(r.run.stderr).toContain("bundle id is io.hylla.mobile.dev, not io.hylla.mobile");
    expect(r.altool).toBeNull();
  });

  it("never uploads an IPA an earlier build left behind", () => {
    // This build exports nothing, so the only IPA on disk is the stale one.
    const r = runUpload({ staleIpa: true, env: { TAURI_IPA_ID: "" } });
    expect(r.run.status).toBe(1);
    expect(r.run.stderr).toContain(`left no IPA at ${ipaRel}`);
    expect(r.altool).toBeNull();
  });

  it("fails when the upload fails", () => {
    const r = runUpload({ env: { ALTOOL_EXIT: "1" } });
    expect(r.altool).not.toBeNull();
    expect(r.run.status).toBe(1);
    expect(r.run.stdout).not.toContain("uploaded build");
  });
});

describe("package.json signed simulator scripts", () => {
  const scriptsOf = json(join(mobile, "package.json")).scripts as Record<string, string>;
  const prod = productOf("tauri.conf.json");
  const dev = productOf("tauri.dev.conf.json");

  it("build the product the config names, signed, dev with the dev config", () => {
    expect(scriptsOf["ios:build:sim:signed"]).toBe(`bash scripts/ios-build-sim-signed.sh '${prod}'`);
    expect(scriptsOf["ios:build:sim:dev:signed"]).toBe(
      `bash scripts/ios-build-sim-signed.sh '${dev}' --config src-tauri/tauri.dev.conf.json`,
    );
  });

  it("build for a device through the same team lookup and leak guard", () => {
    expect(scriptsOf["ios:build"]).toBe("bash scripts/ios-build-sim-signed.sh --device");
    expect(scriptsOf["ios:build:dev"]).toBe(
      "bash scripts/ios-build-sim-signed.sh --device --config src-tauri/tauri.dev.conf.json",
    );
  });

  it("upload to TestFlight through the script that checks the export first", () => {
    expect(scriptsOf["ios:testflight"]).toBe("bash scripts/ios-testflight.sh");
  });

  it("never call tauri's signed build directly, which would skip both", () => {
    for (const [name, command] of Object.entries(scriptsOf)) {
      if (/\btauri ios build\b/.test(command)) expect(command, name).toContain("--no-sign");
    }
  });

  it("install the path tauri moves the signed product to", () => {
    expect(scriptsOf["ios:run:sim:dev"]).toContain(`'src-tauri/gen/apple/build/arm64-sim/${dev}.app'`);
    expect(scriptsOf["ios:run:sim"]).toContain(`'src-tauri/gen/apple/build/arm64-sim/${prod}.app'`);
  });
});
