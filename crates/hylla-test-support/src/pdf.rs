//! A real, parseable one-page PDF, built in memory.
//!
//! Only a PDF makes an ingest write blobs, so a test that asks where blobs land needs one. Built
//! here rather than checked in, so no binary fixture has to be kept in step with the loader.

/// A minimal valid single-page PDF whose page shows `body_text`, with a correct byte-offset `xref`
/// table so a real parser accepts it.
pub fn minimal_pdf_bytes(body_text: &str) -> Vec<u8> {
    let mut buf: Vec<u8> = b"%PDF-1.4\n".to_vec();
    let stream = format!("BT /F1 24 Tf 20 100 Td ({body_text}) Tj ET");
    let objects = [
        "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_owned(),
        "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_owned(),
        "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> >> >>\nendobj\n"
            .to_owned(),
        format!(
            "4 0 obj\n<< /Length {} >>\nstream\n{stream}\nendstream\nendobj\n",
            stream.len()
        ),
        "5 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_owned(),
    ];
    let mut offsets = Vec::with_capacity(objects.len());
    for object in &objects {
        offsets.push(buf.len());
        buf.extend_from_slice(object.as_bytes());
    }
    let xref_offset = buf.len();
    let mut xref = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for offset in &offsets {
        xref.push_str(&format!("{offset:010} 00000 n \n"));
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
    #[test]
    fn every_xref_offset_points_at_its_object() {
        let bytes = minimal_pdf_bytes("hello");
        let text = String::from_utf8(bytes).expect("ascii");
        assert!(text.starts_with("%PDF-1.4\n"));
        let xref = text.find("xref\n").expect("xref");
        let offsets: Vec<usize> = text[xref..]
            .lines()
            .skip(3)
            .take(5)
            .map(|line| line[..10].parse().expect("offset"))
            .collect();
        for (index, offset) in offsets.iter().enumerate() {
            assert!(
                text[*offset..].starts_with(&format!("{} 0 obj", index + 1)),
                "object {} is not at {offset}",
                index + 1
            );
        }
    }
}
