import { defineConfig, devices } from "@playwright/test";
import { armDeclaredCapture, E2E_TRACE } from "../../e2e-failure-evidence";

const report = process.env.HYLLA_CAPTURE_PROBE_REPORT;
if (!report) throw new Error("HYLLA_CAPTURE_PROBE_REPORT is required");
const output = process.env.HYLLA_CAPTURE_PROBE_OUTPUT;
if (!output) throw new Error("HYLLA_CAPTURE_PROBE_OUTPUT is required");
armDeclaredCapture(process.env);

/**
 * A nested run of probes that pass, fail in a test, a hook or a worker exit,
 * and end on a cut protocol message, with the evidence settings and the
 * declared arming the e2e suite runs with, so the outer control
 * (`tests/e2e/protocol-capture.spec.ts`) reads what each one left behind. No
 * backend: the probes need a browser page and nothing else.
 */
export default defineConfig({
  testDir: ".",
  testMatch: "capture.probe.ts",
  outputDir: output,
  workers: 1,
  retries: 0,
  reporter: [["line"], ["json", { outputFile: report }]],
  use: {
    ...devices["Desktop Safari"],
    viewport: { width: 1280, height: 800 },
    trace: E2E_TRACE,
  },
});
