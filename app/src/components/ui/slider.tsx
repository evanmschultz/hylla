import * as React from "react";
import { Slider as SliderPrimitive } from "radix-ui";

import { cn } from "@/lib/utils";

type SliderProps = React.ComponentProps<typeof SliderPrimitive.Root> & {
  /**
   * Accessible names mapped positionally to the rendered thumbs.
   *
   * A root `aria-label` does not name Radix's focusable thumbs. Callers that
   * supply names must supply exactly one nonblank name per thumb.
   */
  thumbAriaLabels?: readonly string[];
  /** Human-readable current values mapped positionally to the rendered thumbs. */
  thumbAriaValueTexts?: readonly string[];
};

function assertThumbTextContract(
  propName: "thumbAriaLabels" | "thumbAriaValueTexts",
  values: readonly string[] | undefined,
  thumbCount: number,
) {
  if (values === undefined) return;
  if (values.length !== thumbCount) {
    throw new Error(
      `Slider ${propName} must contain exactly ${thumbCount} value(s); received ${values.length}.`,
    );
  }
  if (values.some((value) => value.trim().length === 0)) {
    throw new Error(`Slider ${propName} must contain only nonblank values.`);
  }
}

function Slider({
  className,
  defaultValue,
  value,
  min = 0,
  max = 100,
  thumbAriaLabels,
  thumbAriaValueTexts,
  ...props
}: SliderProps) {
  const _values = React.useMemo(
    () =>
      Array.isArray(value)
        ? value
        : Array.isArray(defaultValue)
          ? defaultValue
          : [min],
    [value, defaultValue, min],
  );

  if (_values.length === 0) {
    throw new Error(
      "Slider value/defaultValue must contain at least one thumb value.",
    );
  }
  assertThumbTextContract("thumbAriaLabels", thumbAriaLabels, _values.length);
  assertThumbTextContract(
    "thumbAriaValueTexts",
    thumbAriaValueTexts,
    _values.length,
  );

  return (
    <SliderPrimitive.Root
      data-slot="slider"
      defaultValue={defaultValue}
      value={value}
      min={min}
      max={max}
      className={cn(
        "relative flex w-full touch-none items-center select-none data-disabled:opacity-50 data-vertical:h-full data-vertical:min-h-40 data-vertical:w-auto data-vertical:flex-col",
        className,
      )}
      {...props}
    >
      <SliderPrimitive.Track
        data-slot="slider-track"
        className="relative grow overflow-hidden rounded-full bg-input/90 data-horizontal:h-2 data-horizontal:w-full data-vertical:h-full data-vertical:w-2"
      >
        <SliderPrimitive.Range
          data-slot="slider-range"
          className="absolute bg-primary select-none data-horizontal:h-full data-vertical:w-full"
        />
      </SliderPrimitive.Track>
      {Array.from({ length: _values.length }, (_, index) => (
        <SliderPrimitive.Thumb
          aria-label={thumbAriaLabels?.[index]}
          aria-valuetext={thumbAriaValueTexts?.[index]}
          data-slot="slider-thumb"
          key={index}
          className="block h-4 w-6 shrink-0 rounded-full bg-white shadow-md ring-1 ring-black/10 transition-[color,box-shadow,background-color] select-none not-dark:bg-clip-padding hover:ring-4 hover:ring-ring/30 focus-visible:ring-4 focus-visible:ring-ring/30 focus-visible:outline-hidden disabled:pointer-events-none disabled:opacity-50 data-vertical:h-6 data-vertical:w-4"
        />
      ))}
    </SliderPrimitive.Root>
  );
}

export { Slider };
