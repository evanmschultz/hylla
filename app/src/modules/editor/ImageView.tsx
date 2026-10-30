/**
 * A picture in the file viewer (DL-456), zoomed and panned on its own.
 *
 * The picture claims a two-finger pinch for itself, so the page around it is
 * never zoomed instead: on the phone a page zoom draws the app's frame at the
 * wrong size and place, and leaves the picture no larger. A pinch, a double
 * tap, the buttons and keys all change one zoom level, relative to the size
 * that fits the picture in its room. A pan is the view's own scroll.
 *
 * Full screen is the same view over everything, with one close control; on
 * the desktop Escape closes it too.
 */

import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from "@/components/ui/dialog";
import { useViewZoom } from "@/lib/useViewZoom";
import { cn } from "@/lib/utils";
import Cancel01Icon from "@hugeicons/core-free-icons/Cancel01Icon";
import FullScreenIcon from "@hugeicons/core-free-icons/FullScreenIcon";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  createContext,
  type KeyboardEvent,
  type MouseEvent,
  type ReactElement,
  type ReactNode,
  useContext,
  useEffect,
  useRef,
  useState,
} from "react";
import { useCardFileFull } from "./lib/cardFileView";

/**
 * Whether a picture offers its own Full screen: not where the view around it
 * already gives the file the whole screen, as a card's file on the phone.
 */
export const ImageFullScreenOffered = createContext(true);

interface Size {
  width: number;
  height: number;
}

/** The most a picture zooms past the size that fits it. */
export const IMAGE_ZOOM_MAX = 8;
/**
 * The longest side a zoomed picture is laid out at, in CSS px: a bound on
 * what the browser lays out, tiles and draws as it scrolls, whatever the
 * picture's own size.
 */
export const IMAGE_SIDE_MAX_PX = 8192;
/** One press of a zoom button or key. */
export const IMAGE_ZOOM_STEP = 1.25;
/** Where a double tap zooms to from the size that fits. */
export const DOUBLE_TAP_ZOOM = 2.5;
/** Space kept around a picture at the size that fits. */
const GUTTER = 16;

/**
 * CSS px per picture px at the size that fits `room`. A small picture is
 * shown at its own size, never enlarged to fill, unless `enlarge`: a card's
 * file on the phone fills its screen as Photos does (DL-677 item 1). With
 * nothing measured yet, at its own size.
 */
export function imageFit(natural: Size, room: Size, enlarge = false): number {
  if (natural.width <= 0 || natural.height <= 0) return 1;
  if (room.width <= 0 || room.height <= 0) return 1;
  const fits = Math.min(
    room.width / natural.width,
    room.height / natural.height,
  );
  return enlarge ? fits : Math.min(1, fits);
}

/** The highest zoom for a picture shown at `fitted` when it fits. */
export function imageZoomMax(fitted: Size): number {
  const side = Math.max(fitted.width, fitted.height);
  if (side <= 0) return IMAGE_ZOOM_MAX;
  return Math.max(1, Math.min(IMAGE_ZOOM_MAX, IMAGE_SIDE_MAX_PX / side));
}

/**
 * One zoomable picture with its controls; each instance zooms on its own.
 *
 * `bare` is a card's file on the phone (DL-677 items 1 and 2): the picture
 * fills the screen edge to edge with no frame or toolbar, and zooms by pinch
 * and double tap alone.
 */
function ZoomableImage({
  url,
  name,
  controls,
  bare = false,
}: {
  url: string;
  name: string;
  /** Extra controls at the end of the toolbar. */
  controls?: ReactNode;
  bare?: boolean;
}): ReactElement {
  const [view, setView] = useState<HTMLElement | null>(null);
  const [room, setRoom] = useState<Size>({ width: 0, height: 0 });
  const [natural, setNatural] = useState<Size>({ width: 0, height: 0 });
  const gutter = bare ? 0 : GUTTER;

  // The view's own size decides what fits.
  useEffect(() => {
    if (!view) return;
    const measure = () =>
      setRoom({
        width: Math.max(0, view.clientWidth - 2 * gutter),
        height: Math.max(0, view.clientHeight - 2 * gutter),
      });
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const watch = new ResizeObserver(measure);
    watch.observe(view);
    return () => watch.disconnect();
  }, [view, gutter]);

  const fit = imageFit(natural, room, bare);
  const fitted = { width: natural.width * fit, height: natural.height * fit };
  const max = imageZoomMax(fitted);
  const clamp = (level: number) =>
    Number.isFinite(level) ? Math.min(max, Math.max(1, level)) : 1;
  const { level: zoom, zoomTo, gestures } = useViewZoom(view, clamp);

  // The one double-tap path: WebKit sends a double tap on a surface that
  // does not zoom the page as `dblclick`, as a mouse sends a double click.
  // A second path from the touches would act twice on every double tap.
  const onDoubleClick = (e: MouseEvent) => {
    if (!view) return;
    const box = view.getBoundingClientRect();
    zoomTo(zoom > 1.01 ? 1 : DOUBLE_TAP_ZOOM, {
      x: e.clientX - box.left,
      y: e.clientY - box.top,
    });
  };
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    if (e.key === "+" || e.key === "=") zoomTo(zoom * IMAGE_ZOOM_STEP);
    else if (e.key === "-") zoomTo(zoom / IMAGE_ZOOM_STEP);
    else if (e.key === "0") zoomTo(1);
    else return;
    e.preventDefault();
  };

  const percent = Math.round(zoom * 100);
  const atMin = zoom <= 1;
  const atMax = zoom >= max;
  const known = natural.width > 0 && natural.height > 0;
  const control = "aria-disabled:opacity-50";

  // A bare picture's frame is the screen itself, and a picture drawn edge to
  // edge needs no border to show where it ends.
  const framed = bare ? "" : "rounded-md border border-border shadow-sm";
  return (
    <div className="flex h-full min-h-0 w-full flex-col">
      {!bare && (
        <div
          role="toolbar"
          aria-label="Picture controls"
          // Centred over the picture they act on; on a phone on its side, no
          // room is spent around them.
          className="flex shrink-0 flex-wrap items-center justify-center gap-1 border-b px-2 py-1 short:py-0"
        >
          {/* aria-disabled, not disabled, at a limit: a disabled control drops
            keyboard focus to the page. */}
          <Button
            variant="outline"
            size="icon-touch"
            aria-label="Zoom out"
            aria-disabled={atMin || undefined}
            className={control}
            onClick={() => !atMin && zoomTo(zoom / IMAGE_ZOOM_STEP)}
          >
            <span aria-hidden="true">−</span>
          </Button>
          <span
            data-testid="image-zoom"
            className="w-12 text-center text-label tabular-nums"
          >
            {`${percent}%`}
          </span>
          <Button
            variant="outline"
            size="icon-touch"
            aria-label="Zoom in"
            aria-disabled={atMax || undefined}
            className={control}
            onClick={() => !atMax && zoomTo(zoom * IMAGE_ZOOM_STEP)}
          >
            <span aria-hidden="true">+</span>
          </Button>
          <Button
            variant="outline"
            size="touch"
            aria-disabled={atMin || undefined}
            className={control}
            onClick={() => zoomTo(1)}
          >
            Fit
          </Button>
          {controls}
        </div>
      )}
      <section
        ref={setView}
        data-testid="image-stage"
        data-zoom={percent}
        aria-label={`${name}, ${percent}%`}
        // biome-ignore lint/a11y/noNoninteractiveTabindex: a scrolling region must take keyboard focus to scroll and zoom
        tabIndex={0}
        onKeyDown={onKeyDown}
        onDoubleClick={onDoubleClick}
        className="min-h-0 flex-1 overflow-auto overscroll-contain bg-background focus-visible:outline-2 focus-visible:outline-ring"
      >
        <div
          // One finger scrolls; two are the picture's, so the page never
          // zooms instead.
          style={{
            touchAction: "pan-x pan-y",
            minWidth: "100%",
            minHeight: "100%",
            width: "max-content",
            padding: gutter,
          }}
          className="flex items-center justify-center"
          {...gestures}
        >
          <img
            src={url}
            data-testid="editor-image"
            alt={name}
            decoding="async"
            onLoad={(e) =>
              setNatural({
                width: e.currentTarget.naturalWidth,
                height: e.currentTarget.naturalHeight,
              })
            }
            // A held finger here belongs to the zoom and the pan, never to the
            // system's save-and-share sheet.
            className={cn(
              known
                ? "block max-w-none shrink-0 select-none [-webkit-touch-callout:none]"
                : "block max-h-full max-w-full select-none [-webkit-touch-callout:none]",
              framed,
            )}
            style={{
              ...(known
                ? {
                    width: fitted.width * zoom,
                    height: fitted.height * zoom,
                  }
                : {}),
              backgroundImage:
                "conic-gradient(var(--muted) 0.25turn, transparent 0.25turn 0.5turn, var(--muted) 0.5turn 0.75turn, transparent 0.75turn)",
              backgroundSize: "20px 20px",
            }}
          />
        </div>
      </section>
    </div>
  );
}

/** A picture with zoom, and the same view full screen on request. */
export function ImageView({
  url,
  name,
}: {
  url: string;
  name: string;
}): ReactElement {
  const [full, setFull] = useState(false);
  const opener = useRef<HTMLButtonElement>(null);
  const bare = useCardFileFull() !== null;
  if (!useContext(ImageFullScreenOffered)) {
    return <ZoomableImage url={url} name={name} bare={bare} />;
  }
  return (
    <>
      <ZoomableImage
        url={url}
        name={name}
        controls={
          <Button
            ref={opener}
            variant="outline"
            size="icon-touch"
            aria-label="Full screen"
            onClick={() => setFull(true)}
          >
            <HugeiconsIcon icon={FullScreenIcon} strokeWidth={2} />
          </Button>
        }
      />
      <Dialog open={full} onOpenChange={setFull}>
        <DialogContent
          data-image-fullscreen=""
          showCloseButton={false}
          // Back to the control that opened it, which the dialog was not
          // opened through a trigger to know.
          onCloseAutoFocus={(e) => {
            if (opener.current?.isConnected) {
              e.preventDefault();
              opener.current.focus();
            }
          }}
          className="inset-0 top-0 left-0 flex h-dvh max-h-none w-full max-w-none translate-x-0 translate-y-0 flex-col gap-0 rounded-none bg-background p-0 ring-0 sm:max-w-none"
          style={{
            paddingTop: "var(--safe-top, 0px)",
            paddingBottom: "var(--safe-bottom, 0px)",
          }}
        >
          {/* The same side padding as the toolbar under it, so the close
              and the zoom controls end on one edge. */}
          <div className="flex shrink-0 items-center gap-2 border-b py-1 pr-2 pl-3">
            <DialogTitle className="min-w-0 flex-1 truncate">
              {name}
            </DialogTitle>
            <DialogDescription className="sr-only">
              Pinch, double-tap or use the buttons to zoom.
            </DialogDescription>
            <DialogClose asChild>
              <Button
                variant="outline"
                size="icon-touch"
                aria-label="Close full screen"
              >
                <HugeiconsIcon icon={Cancel01Icon} strokeWidth={2} />
              </Button>
            </DialogClose>
          </div>
          <div className="min-h-0 flex-1">
            <ZoomableImage url={url} name={name} />
          </div>
        </DialogContent>
      </Dialog>
    </>
  );
}
