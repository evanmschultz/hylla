/** Non-embedded standard fonts expose device-font fallback in a real viewer. */
export const STANDARD14 = [
  "Helvetica",
  "Helvetica-Bold",
  "Helvetica-Oblique",
  "Helvetica-BoldOblique",
  "Times-Roman",
  "Times-Bold",
  "Times-Italic",
  "Times-BoldItalic",
  "Courier",
  "Courier-Bold",
  "Courier-Oblique",
  "Courier-BoldOblique",
  "Symbol",
  "ZapfDingbats",
] as const;

/** One labelled row per font; Symbol and Dingbats also carry their encoded glyphs. */
export function standard14Pdf(): Uint8Array {
  const resources = STANDARD14.map((_, i) => `/F${i} ${5 + i} 0 R`).join(" ");
  const rows = STANDARD14.map((font, i) => {
    const y = 740 - i * 48;
    const sample =
      font === "Symbol"
        ? "abcW"
        : font === "ZapfDingbats"
          ? "3456"
          : "Aa Bb 0123";
    return `BT /F0 12 Tf 36 ${y + 18} Td (${font}) Tj ET\nBT /F${i} 20 Tf 36 ${y} Td (${sample}) Tj ET`;
  }).join("\n");
  const objects = [
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << ${resources} >> >> >>`,
    `<< /Length ${rows.length} >>\nstream\n${rows}\nendstream`,
    ...STANDARD14.map(
      (font) => `<< /Type /Font /Subtype /Type1 /BaseFont /${font} >>`,
    ),
  ];
  let pdf = "%PDF-1.4\n";
  const offsets = objects.map((object, i) => {
    const offset = pdf.length;
    pdf += `${i + 1} 0 obj\n${object}\nendobj\n`;
    return offset;
  });
  const xref = pdf.length;
  pdf += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`;
  pdf += offsets
    .map((offset) => `${String(offset).padStart(10, "0")} 00000 n \n`)
    .join("");
  pdf += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
  return new TextEncoder().encode(pdf);
}
