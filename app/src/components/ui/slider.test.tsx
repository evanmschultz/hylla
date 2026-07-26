import { renderToStaticMarkup } from "react-dom/server"
import { describe, expect, it } from "vitest"
import { Slider } from "./slider"

function sliderAttributes(markup: string): string[] {
  return Array.from(
    markup.matchAll(/<span\b([^>]*\brole="slider"[^>]*)>/g),
    (match) => match[1]
  )
}

function rootAttributes(markup: string): string {
  return markup.match(/<span\b([^>]*\bdata-slot="slider"[^>]*)>/)?.[1] ?? ""
}

describe("Slider thumb accessible names", () => {
  it("maps an explicit accessible name and value text to its focusable thumb", () => {
    const markup = renderToStaticMarkup(
      <Slider
        value={[1]}
        thumbAriaLabels={["UI zoom level"]}
        thumbAriaValueTexts={["100%"]}
      />
    )
    const thumbs = sliderAttributes(markup)

    expect(thumbs).toHaveLength(1)
    expect(thumbs[0]).toContain('aria-label="UI zoom level"')
    expect(thumbs[0]).toContain('aria-valuetext="100%"')
    expect(markup).not.toContain("thumbAriaLabels")
    expect(markup).not.toContain("thumbAriaValueTexts")
    expect(markup).not.toContain("aria-labelledby")
    expect(rootAttributes(markup)).not.toContain("aria-label")
    expect(rootAttributes(markup)).not.toContain("aria-valuetext")
  })

  it("maps multi-thumb names and value texts positionally without element ids", () => {
    const markup = renderToStaticMarkup(
      <Slider
        defaultValue={[20, 80]}
        thumbAriaLabels={["Minimum price", "Maximum price"]}
        thumbAriaValueTexts={["$20", "$80"]}
      />
    )
    const thumbs = sliderAttributes(markup)

    expect(thumbs).toHaveLength(2)
    expect(thumbs[0]).toContain('aria-label="Minimum price"')
    expect(thumbs[0]).toContain('aria-valuetext="$20"')
    expect(thumbs[1]).toContain('aria-label="Maximum price"')
    expect(thumbs[1]).toContain('aria-valuetext="$80"')
    expect(markup).not.toMatch(/\sid=/)
    expect(markup).not.toContain("aria-labelledby")
  })

  it("matches Radix's implicit single-thumb value at min", () => {
    const markup = renderToStaticMarkup(
      <Slider
        min={10}
        thumbAriaLabels={["Temperature"]}
        thumbAriaValueTexts={["10 degrees"]}
      />
    )
    const thumbs = sliderAttributes(markup)

    expect(thumbs).toHaveLength(1)
    expect(thumbs[0]).toContain('aria-label="Temperature"')
    expect(thumbs[0]).toContain('aria-valuetext="10 degrees"')
  })

  it.each([
    { values: [50], labels: [] },
    { values: [20, 80], labels: ["Range"] },
    { values: [50], labels: ["Value", "Duplicate"] },
  ])(
    "rejects $labels.length labels for $values.length rendered thumbs",
    ({ values, labels }) => {
      expect(() =>
        renderToStaticMarkup(
          <Slider value={values} thumbAriaLabels={labels} />
        )
      ).toThrow(
        `Slider thumbAriaLabels must contain exactly ${values.length} value(s); received ${labels.length}.`
      )
    }
  )

  it.each(["", " ", "\n\t"])(
    "rejects a blank thumb label without a fallback (%j)",
    (label) => {
      expect(() =>
        renderToStaticMarkup(
          <Slider
            aria-label="Root range label"
            value={[50]}
            thumbAriaLabels={[label]}
          />
        )
      ).toThrow("Slider thumbAriaLabels must contain only nonblank values.")
    }
  )

  it.each([
    { texts: [], expected: 0 },
    { texts: ["20%", "80%"], expected: 2 },
  ])(
    "rejects $texts.length value texts for one rendered thumb",
    ({ texts, expected }) => {
      expect(() =>
        renderToStaticMarkup(
          <Slider
            value={[0.5]}
            thumbAriaLabels={["Opacity"]}
            thumbAriaValueTexts={texts}
          />
        )
      ).toThrow(
        `Slider thumbAriaValueTexts must contain exactly 1 value(s); received ${expected}.`
      )
    }
  )

  it("rejects blank value text without using the numeric value as fallback", () => {
    expect(() =>
      renderToStaticMarkup(
        <Slider
          value={[0.5]}
          thumbAriaLabels={["Opacity"]}
          thumbAriaValueTexts={[" "]}
        />
      )
    ).toThrow("Slider thumbAriaValueTexts must contain only nonblank values.")
  })

  it.each([
    { source: "controlled value", props: { value: [] as number[] } },
    {
      source: "defaultValue",
      props: { defaultValue: [] as number[] },
    },
  ])("rejects an empty $source array", ({ props }) => {
    expect(() => renderToStaticMarkup(<Slider {...props} />)).toThrow(
      "Slider value/defaultValue must contain at least one thumb value."
    )
  })
})
