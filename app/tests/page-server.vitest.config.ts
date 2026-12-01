import { defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    include: [
      "tests/page-server.test.ts",
      "tests/page-server-watch.test.ts",
      "tests/nested-runner.test.ts",
    ],
    environment: "node",
    fileParallelism: false,
  },
});
