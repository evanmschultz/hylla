type Props = {
  title: string;
  /** One line. Rule Zero: more on request, never a paragraph first. */
  line: string;
  action: string;
  onOpen: () => void;
};

/** Where a live view cannot fit (the phone's drawer): one line and a way to open it. */
export function FeatureLaunchPanel({ title, line, action, onOpen }: Props) {
  return (
    <div className="flex h-full min-h-0 flex-col gap-3 p-3">
      <h2 className="text-sm font-semibold text-foreground">{title}</h2>
      <p className="text-xs leading-relaxed text-muted-foreground">{line}</p>
      <button
        type="button"
        onClick={onOpen}
        className="w-full cursor-pointer rounded-md border border-border/60 bg-card px-3 py-2 text-xs font-medium text-foreground outline-none hover:bg-foreground/[0.06] focus-visible:ring-2 focus-visible:ring-primary/40"
      >
        {action}
      </button>
    </div>
  );
}
