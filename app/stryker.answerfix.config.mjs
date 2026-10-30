import base from "./stryker.config.mjs";

export default {
  ...base,
  vitest: {
    ...base.vitest,
    configFile: "vitest.answerfix-mutation.config.ts",
  },
  // A narrow probe must execute its mutants, not reuse a broader run's result.
  incremental: false,
  mutate: [
    "src/lib/boardReader.ts:315-330",
    "src/features/kanban/KanbanCardDetail.tsx:837-838",
    "src/features/kanban/KanbanCardDetail.tsx:844-862",
    "src/features/kanban/KanbanCardDetail.tsx:1856-1859",
    "src/features/kanban/KanbanCardDetail.tsx:4492-4509",
    "src/features/kanban/KanbanCardDetail.tsx:4536-4536",
  ],
  htmlReporter: { fileName: ".stryker/answerfix-report.html" },
  jsonReporter: { fileName: ".stryker/answerfix-report.json" },
};
