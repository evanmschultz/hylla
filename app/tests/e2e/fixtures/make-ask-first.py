"""Writes one `ask-first-<project>.pdf` per viewport project.

The board-attachments spec answers "trust this file?" on these. Hylla keeps
that answer per file, by path and content, and the projects run at the same
time against one backend, so each project needs a file no other project
answers for.

Run: python3 -B app/tests/e2e/fixtures/make-ask-first.py
The output is byte-for-byte the same on every run.
"""

from pathlib import Path

PROJECTS = ["mobile-375x667", "tablet-768x1024", "desktop-1280x800"]
HERE = Path(__file__).parent


def build(project: str) -> bytes:
    stream = "\n".join(
        [
            "BT",
            "/F1 26 Tf",
            "72 700 Td",
            "(Hylla asks before it opens this file) Tj",
            "/F1 14 Tf",
            "0 -40 Td",
            f"(Ask-first fixture for {project}.) Tj",
            "ET",
        ]
    ).encode("ascii")
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [4 0 R] /Count 1 >>",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
        b"/Resources << /Font << /F1 3 0 R >> >> /Contents 5 0 R >>",
        f"<< /Length {len(stream)} >>\nstream\n".encode("ascii") + stream + b"\nendstream",
    ]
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
    for project in PROJECTS:
        out = HERE / f"ask-first-{project}.pdf"
        out.write_bytes(build(project))
        print(f"{out.name}: {out.stat().st_size} bytes")
