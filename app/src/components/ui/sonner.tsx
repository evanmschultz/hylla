import { isPhoneBuild } from "@/modules/settings/settingsSheet";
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
          "--border-radius": "var(--radius)",
        } as React.CSSProperties
      }
      // sonner paints descriptions a fixed grey that ignores the theme; the
      // theme's muted text is the colour every shipped theme is AA-tested for.
      // `!` because sonner's attribute selector outranks one class.
      toastOptions={{ classNames: { description: "text-muted-foreground!" } }}
      // On the phone there is no Alt+T to press, and a named section is a
      // landmark a screen reader stops on while it holds nothing. Its name
      // is taken off once drawn (sonner always gives one, and draws it once):
      // unnamed, it is still the live region that says each toast.
      {...(isPhoneBuild() && {
        hotkey: [],
        ref: (el: HTMLElement | null) => el?.removeAttribute("aria-label"),
      })}
      {...props}
    />
  );
};

export { Toaster };
