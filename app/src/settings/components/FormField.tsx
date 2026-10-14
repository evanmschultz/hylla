import { Label } from "@/components/ui/label";

/**
 * One labelled control in a settings form: the label names the control for a
 * screen reader, and a hint, when given, sits under it and is announced with
 * it through `aria-describedby` on the control (`<id>-hint`).
 */
export function FormField({
  label,
  id,
  hint,
  note,
  error,
  children,
}: {
  label: string;
  id: string;
  /** One short line under the control, announced with it via `aria-describedby`. */
  hint?: string;
  /**
   * A spoken slot for something that HAPPENED to this field, mounted for as
   * long as the field is — empty text included.
   *
   * `role="status"` carries an implicit `aria-live="polite"`, so the words are
   * announced at the next quiet moment rather than cutting across the typing
   * that caused them. The region is kept MOUNTED and only its contents change,
   * because one that arrives together with its words is announced unevenly
   * across screen readers (ARIA APG, live-region practice: the region is the
   * container, the change is its content). `aria-describedby` is the wrong
   * instrument here — a description is spoken when the control takes focus,
   * and focus is already in the field that triggered this.
   */
  note?: { testId: string; text: string };
  /**
   * Why this field's value was refused, right under the control so the words
   * sit beside what caused them. The control names it in its
   * `aria-describedby` (`<id>-error`) and sets `aria-invalid`.
   */
  error?: { testId: string; text: string } | null;
  children: React.ReactNode;
}) {
  return (
    <div className="flex flex-col gap-1.5">
      <Label htmlFor={id}>{label}</Label>
      {children}
      {error ? (
        <p
          id={`${id}-error`}
          role="alert"
          data-tone="error"
          data-testid={error.testId}
          className="text-small text-destructive"
        >
          {error.text}
        </p>
      ) : null}
      {hint ? (
        <p id={`${id}-hint`} className="text-small text-muted-foreground">
          {hint}
        </p>
      ) : null}
      {/* UNDER the hint: how to fill the field is what a first read needs, and
          an event that has not happened yet must not come first. `empty:` keeps
          the silent region out of the layout without taking it out of the
          accessibility tree, which `hidden` would. */}
      {note ? (
        <p
          role="status"
          data-testid={note.testId}
          className="text-small text-foreground empty:sr-only"
        >
          {note.text}
        </p>
      ) : null}
    </div>
  );
}
