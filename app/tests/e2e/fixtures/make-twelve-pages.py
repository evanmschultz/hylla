"""Writes `twelve-pages.pdf`, the PDF the board-attachments spec opens.

Hylla's own file, so it can be tracked: twelve Letter pages, each saying which
page it is. No font is embedded. The words are Helvetica, which the device
supplies; one line is ZapfDingbats, which no device has, so showing a page
also proves the app serves pdf.js that font from its own bundle.

Run: python3 -B app/tests/e2e/fixtures/make-twelve-pages.py
The output is byte-for-byte the same on every run.
"""

from pathlib import Path

PAGES = 12
OUT = Path(__file__).with_name("twelve-pages.pdf")


def content(n: int) -> bytes:
    lines = [
        "BT",
        "/F1 30 Tf",
        "72 700 Td",
        f"(Hylla PDF fixture page {n} of {PAGES}) Tj",
        "/F1 14 Tf",
        "0 -40 Td",
        "(Opened from the linked file. Nothing is copied.) Tj",
        "/F2 14 Tf",
        "0 -22 Td",
        # Check marks and stars in ZapfDingbats.
        "(4 4 4 H H H) Tj",
        "/F1 14 Tf",
    ]
    for row in range(1, 24):
        lines += ["0 -22 Td", f"(Page {n}, line {row}: the quick brown fox jumps over the lazy dog.) Tj"]
    lines.append("ET")
    return "\n".join(lines).encode("ascii")


def build() -> bytes:
    first_page = 5
    objects: list[bytes] = []
    kids = " ".join(f"{first_page + 2 * i} 0 R" for i in range(PAGES))
    objects.append(b"<< /Type /Catalog /Pages 2 0 R >>")
    objects.append(f"<< /Type /Pages /Kids [{kids}] /Count {PAGES} >>".encode("ascii"))
    objects.append(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
    objects.append(b"<< /Type /Font /Subtype /Type1 /BaseFont /ZapfDingbats >>")
    for i in range(PAGES):
        stream = content(i + 1)
        objects.append(
            (
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
                "/Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> "
                f"/Contents {first_page + 1 + 2 * i} 0 R >>"
            ).encode("ascii")
        )
        objects.append(
            f"<< /Length {len(stream)} >>\nstream\n".encode("ascii") + stream + b"\nendstream"
        )

    out = bytearray(b"%PDF-1.4\n")
    offsets = []
    for number, body in enumerate(objects, start=1):
        offsets.append(len(out))
        out += f"{number} 0 obj\n".encode("ascii") + body + b"\nendobj\n"
    xref = len(out)
    out += f"xref\n0 {len(objects) + 1}\n".encode("ascii")
    out += b"0000000000 65535 f \n"
    for offset in offsets:
        out += f"{offset:010d} 00000 n \n".encode("ascii")
    out += (
        f"trailer\n<< /Size {len(objects) + 1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
    ).encode("ascii")
    return bytes(out)


if __name__ == "__main__":
    OUT.write_bytes(build())
    print(f"{OUT.name}: {OUT.stat().st_size} bytes, {PAGES} pages")
