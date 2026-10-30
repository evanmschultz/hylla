import { defineConfig } from "vitest/config";
import base from "./vite.config";

export default defineConfig(async (env) => {
  const config = await base(env);
  return {
    ...config,
    test: {
      ...config.test,
      // The guard probe needs its real component and reader, not every consumer.
      projects: [
        {
          extends: true,
          test: {
            name: "answerfix-mutation",
            include: [
              "src/lib/boardReader.test.ts",
              "src/features/kanban/KanbanCardDetail.test.tsx",
            ],
            testNamePattern: "BoardReader|retained thread freshness|an answer that fails",
          },
        },
      ],
    },
  };
});
