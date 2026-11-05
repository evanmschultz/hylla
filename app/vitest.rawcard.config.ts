import { defineConfig } from "vitest/config";
import viteConfig from "./vite.config";

export default defineConfig(async (env) => {
  const config = await viteConfig(env);
  const app = config.test?.projects?.find(
    (project) =>
      typeof project === "object" &&
      project !== null &&
      "test" in project &&
      project.test?.name === "app",
  );
  if (!app || typeof app !== "object" || !("test" in app)) {
    throw new Error("The raw-card test selection requires the app project");
  }

  return {
    ...config,
    test: {
      ...config.test,
      projects: [
        {
          ...app,
          test: {
            ...app.test,
            // Related-file selection must stay inside the intended baseline.
            include: [
              "src/features/kanban/CardEditText.test.tsx",
              "src/features/kanban/CardRecipients.test.tsx",
              "src/features/kanban/KanbanCardDetail.actions.test.tsx",
              "src/features/kanban/KanbanCardDetail.nesting.test.tsx",
              "src/features/kanban/KanbanCardDetail.rawcard.test.tsx",
            ],
          },
        },
      ],
    },
  };
});
