type Props = {
  title: string;
  description?: string;
  /** 2 for a part inside a tab, under the tab's own title. */
  level?: 1 | 2;
};

export function SectionHeader({ title, description, level = 1 }: Props) {
  const Heading = level === 1 ? "h1" : "h2";
  return (
    <div className="flex flex-col gap-1" data-setting-title={title}>
      <Heading
        className={
          level === 1
            ? "text-page tracking-tight"
            : "text-section tracking-tight"
        }
      >
        {title}
      </Heading>
      {description ? (
        <p className="text-body text-muted-foreground">{description}</p>
      ) : null}
    </div>
  );
}
