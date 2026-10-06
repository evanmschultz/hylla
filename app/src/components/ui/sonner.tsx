import { useTheme } from "@/modules/theme";
import { Toaster as Sonner, type ToasterProps } from "sonner";

const Toaster = ({ ...props }: ToasterProps) => {
  const { resolvedMode } = useTheme();

  return (
    <Sonner
      theme={resolvedMode}
      className="toaster group"
      style={
        {
          "--normal-bg": "var(--popover)",
          "--normal-text": "var(--popover-foreground)",
          "--normal-border": "var(--border)",
          "--border-radius": "var(--radius-2xl)",
        } as React.CSSProperties
      }
      // sonner paints descriptions a fixed grey that ignores the theme; the
      // theme's muted text is the colour every shipped theme is AA-tested for.
      // `!` because sonner's attribute selector outranks one class.
      toastOptions={{ classNames: { description: "text-muted-foreground!" } }}
      {...props}
    />
  );
};

export { Toaster };
