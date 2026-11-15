import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it, type TestContext } from "vitest";
import { linkStubTool } from "./keychainFixture";
import { fixtureRepo, genRel, git, roots, TEAM, warmFixtureRepos } from "./signedRepoFixture";

warmFixtureRepos({ tauri: true });

const mobile = dirname(dirname(fileURLToPath(import.meta.url)));

// The script's checks are only as good as the plist reads behind them, so they
// run against the real plutil, which only macOS has; a stand-in would test a
// parser of ours instead. Elsewhere every case that reaches plutil is skipped,
// with this note in the report.
const onMac = process.platform === "darwin";
const needsPlutil = (ctx: TestContext) =>
  ctx.skip(!onMac, "needs the real plutil, which only macOS has; the pre-push gate's vitest-mobile tier runs it on macOS");

/**
 * The TestFlight upload, run on the real bytes in a fixture repo. tauri, codesign
 * and xcrun are stand-ins: tauri exports a minimal IPA, codesign prints the
 * entitlements a test hands it, and xcrun records the altool call, so nothing
 * reaches Apple. unzip and plutil are the real tools.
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

  it("builds the App Store export with a new build number and uploads it with the API key", (ctx) => {
    needsPlutil(ctx);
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

  it("refuses arguments, so no other config reaches TestFlight", () => {
    const r = runUpload({ args: ["--config", "src-tauri/other.conf.json"] });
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
  it("never lets xcodebuild register a device by default", (ctx) => {
    needsPlutil(ctx);
    const r = runUpload();
    expect(r.run.status).toBe(0);
    expect(r.xcodebuild).toBe(
      "-downloadPlatform iOS\n-allowProvisioningUpdates -scheme hylla-mobile_iOS -sdk iphoneos archive\n",
    );
  });

  it("lets xcodebuild register the connected device with --register-devices, on portal calls only", (ctx) => {
    needsPlutil(ctx);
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

  it("does not upload a development-push build", (ctx) => {
    needsPlutil(ctx);
    const r = runUpload({ aps: "development" });
    expect(r.run.status).toBe(1);
    expect(r.run.stderr).toContain("aps-environment is development, not production");
    expect(r.altool).toBeNull();
    expect(r.out).not.toContain(TEAM);
  });

  it("does not upload a debuggable build", (ctx) => {
    needsPlutil(ctx);
    const r = runUpload({ debuggable: true });
    expect(r.run.status).toBe(1);
    expect(r.run.stderr).toContain("get-task-allow");
    expect(r.altool).toBeNull();
  });

  it("does not upload an app with another bundle id", (ctx) => {
    needsPlutil(ctx);
    const r = runUpload({ ipaId: "io.hylla.mobile.test" });
    expect(r.run.status).toBe(1);
    expect(r.run.stderr).toContain("bundle id is io.hylla.mobile.test, not io.hylla.mobile");
    expect(r.altool).toBeNull();
  });

  it("never uploads an IPA an earlier build left behind", (ctx) => {
    needsPlutil(ctx);
    // This build exports nothing, so the only IPA on disk is the stale one.
    const r = runUpload({ staleIpa: true, env: { TAURI_IPA_ID: "" } });
    expect(r.run.status).toBe(1);
    expect(r.run.stderr).toContain(`left no IPA at ${ipaRel}`);
    expect(r.altool).toBeNull();
  });

  it("fails when the upload fails", (ctx) => {
    needsPlutil(ctx);
    const r = runUpload({ env: { ALTOOL_EXIT: "1" } });
    expect(r.altool).not.toBeNull();
    expect(r.run.status).toBe(1);
    expect(r.run.stdout).not.toContain("uploaded build");
  });
});

describe("what the upload leaves to the app it uploads", () => {
  // The script says the export-compliance answer lives in the app's plist, so
  // an upload is never held for the question; read with the real plutil.
  it("the shipped iOS plist declares the app's export compliance", (ctx) => {
    needsPlutil(ctx);
    const read = spawnSync(
      "plutil",
      ["-extract", "ITSAppUsesNonExemptEncryption", "raw", "-o", "-", join(mobile, "src-tauri/Info.ios.plist")],
      { encoding: "utf8" },
    );
    expect(read.stderr).toBe("");
    expect([read.status, read.stdout.trim()]).toEqual([0, "false"]);
  });

  it("package.json uploads through the script that checks the export first", () => {
    const scriptsOf = JSON.parse(readFileSync(join(mobile, "package.json"), "utf8")).scripts as Record<string, string>;
    expect(scriptsOf["ios:testflight"]).toBe("bash scripts/ios-testflight.sh");
  });
});
