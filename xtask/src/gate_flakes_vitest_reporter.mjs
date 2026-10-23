// The gate's second vitest report: what vitest's JSON report leaves out. That report has no field
// for an error raised outside a test (a suite or file hook, a collection error) or for an
// unhandled error, so a run with one beside a timed-out test reads as only the timeout. This
// reporter writes them, through vitest's public Reporter API (`onTestRunEnd`), to the file named
// by GATE_FLAKES_VITEST_REPORT. `xtask/src/gate_flakes.rs` writes this file out and reads its report.
import { writeFileSync } from "node:fs";

const said = (errors) =>
  (errors ?? []).map((e) => {
    const name = e?.name ?? "Error";
    const message = e?.message ?? String(e);
    return `${name}: ${message}`;
  });

// The JSON report's `fullName`: ancestor titles, then the test's own, joined by single spaces.
const jestName = (test) => {
  const titles = [test.name];
  for (let p = test.parent; p && p.type === "suite"; p = p.parent) titles.unshift(p.name);
  return titles.join(" ");
};

export default class GateFlakesReporter {
  constructor() {
    this.out = process.env.GATE_FLAKES_VITEST_REPORT;
    if (!this.out) {
      throw new Error("GATE_FLAKES_VITEST_REPORT names no file for the gate's vitest report");
    }
  }

  onTestRunEnd(testModules, unhandledErrors, reason) {
    const modules = testModules.map((m) => ({
      id: m.moduleId,
      state: m.state(),
      errors: said(m.errors()),
      suites: [...m.children.allSuites()].map((s) => ({
        name: s.fullName,
        state: s.state(),
        errors: said(s.errors()),
      })),
      tests: [...m.children.allTests()].map((t) => {
        const d = t.diagnostic();
        return {
          name: jestName(t),
          state: t.result().state,
          end: d ? d.startTime + d.duration : null,
        };
      }),
    }));
    writeFileSync(
      this.out,
      JSON.stringify({ reason, unhandled: said(unhandledErrors), modules }),
    );
  }
}
