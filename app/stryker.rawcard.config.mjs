import base from "./stryker.config.mjs";

export default {
  ...base,
  incremental: false,
  mutate: [
    "src/features/kanban/CardEditText.tsx:100-100",
    "src/features/kanban/CardRecipients.tsx:66-69",
    "src/features/kanban/CardRecipients.tsx:80-81",
    "src/features/kanban/CardRecipients.tsx:86-86",
    "src/features/kanban/CardRecipients.tsx:89-94",
    "src/features/kanban/CardRecipients.tsx:100-104",
    "src/features/kanban/CardRecipients.tsx:114-117",
    "src/features/kanban/CardRecipients.tsx:187-187",
    "src/features/kanban/KanbanCardDetail.tsx:3630-3630",
    "src/features/kanban/KanbanCardDetail.tsx:3659-3659",
    "src/features/kanban/KanbanCardDetail.tsx:3846-3851",
    "src/features/kanban/KanbanCardDetail.tsx:3890-3893",
    "src/features/kanban/KanbanCardDetail.tsx:4155-4184",
    "src/features/kanban/KanbanCardDetail.tsx:4242-4253",
  ],
};
