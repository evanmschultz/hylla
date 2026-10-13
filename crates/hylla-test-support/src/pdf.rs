//! Real, parseable PDFs, built in memory.
//!
//! Only a PDF makes an ingest write blobs, so a test that asks where blobs land needs one. Built
//! here rather than checked in, so no binary fixture has to be kept in step with the loader.

use std::fmt::Write as _;

/// A minimal valid single-page PDF whose page shows `body_text`, with a correct byte-offset `xref`
/// table so a real parser accepts it.
pub fn minimal_pdf_bytes(body_text: &str) -> Vec<u8> {
    let stream = format!("BT /F1 24 Tf 20 100 Td ({}) Tj ET", escaped(body_text));
    assemble(&[
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> >> >>"
            .to_owned(),
        content(&stream),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
    ])
}

/// A PDF with one page per entry of `pages`, each showing its lines top to bottom, one text line
/// each. An empty line leaves a line's height blank; a page with no lines shows nothing.
pub fn paged_pdf_bytes(pages: &[&[&str]]) -> Vec<u8> {
    // Objects 1-3 are the catalog, the page tree and the font; page `i` is object `4 + 2i` and
    // its content stream `5 + 2i`.
    let kids: Vec<String> = (0..pages.len())
        .map(|i| format!("{} 0 R", 4 + 2 * i))
        .collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            pages.len()
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
    ];
    for (i, lines) in pages.iter().enumerate() {
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents {} 0 R \
             /Resources << /Font << /F1 3 0 R >> >> >>",
            5 + 2 * i
        ));
        let mut stream = String::new();
        if !lines.is_empty() {
            stream.push_str("BT /F1 12 Tf 14 TL 72 720 Td");
            for line in *lines {
                write!(stream, " ({}) Tj T*", escaped(line)).expect("write to String");
            }
            stream.push_str(" ET");
        }
        objects.push(content(&stream));
    }
    assemble(&objects)
}

/// `text` as a PDF literal string's body.
fn escaped(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)")
}

fn content(stream: &str) -> String {
    format!(
        "<< /Length {} >>\nstream\n{stream}\nendstream",
        stream.len()
    )
}

/// `objects` numbered from 1, behind the header and ahead of an `xref` table whose every offset
/// points at its object, and a trailer rooted at object 1.
fn assemble(objects: &[String]) -> Vec<u8> {
    let mut buf: Vec<u8> = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::with_capacity(objects.len());
    for (i, body) in objects.iter().enumerate() {
        offsets.push(buf.len());
        buf.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
    }
    let xref_offset = buf.len();
    let mut xref = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for offset in &offsets {
        writeln!(xref, "{offset:010} 00000 n ").expect("write to String");
    }
    buf.extend_from_slice(xref.as_bytes());
    buf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF",
            objects.len() + 1
        )
        .as_bytes(),
    );
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every `xref` offset points at the object it names, which is what a parser checks first.
    fn assert_offsets_point_at_their_objects(bytes: Vec<u8>, count: usize) {
        let text = String::from_utf8(bytes).expect("ascii");
        assert!(text.starts_with("%PDF-1.4\n"));
        assert!(text.ends_with("%%EOF"));
        let xref = text.find("xref\n").expect("xref");
        let offsets: Vec<usize> = text[xref..]
            .lines()
            .skip(3)
            .take(count)
            .map(|line| line[..10].parse().expect("offset"))
            .collect();
        assert_eq!(offsets.len(), count);
        for (index, offset) in offsets.iter().enumerate() {
            assert!(
                text[*offset..].starts_with(&format!("{} 0 obj", index + 1)),
                "object {} is not at {offset}",
                index + 1
            );
        }
    }

    #[test]
    fn every_xref_offset_points_at_its_object() {
        assert_offsets_point_at_their_objects(minimal_pdf_bytes("hello"), 5);
    }

    #[test]
    fn every_xref_offset_of_a_paged_pdf_points_at_its_object() {
        let bytes = paged_pdf_bytes(&[&["one", "", "two (2)"], &[], &["three"]]);
        assert_offsets_point_at_their_objects(bytes, 3 + 2 * 3);
    }

    #[test]
    fn a_literal_string_escapes_its_delimiters() {
        assert_eq!(escaped(r"a (b) \c"), r"a \(b\) \\c");
    }
}
