type Props = {
  title: string;
  description?: string;
};

export function SectionHeader({ title, description }: Props) {
  return (
    <div className="flex flex-col gap-1" data-setting-title={title}>
      <h1 className="text-[1.125rem] font-semibold tracking-tight">{title}</h1>
      {description ? (
        <p className="text-[0.75rem] text-muted-foreground">{description}</p>
      ) : null}
    </div>
  );
}
