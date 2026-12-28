//! Keep worktree, staged and historical parsing on the same decoding path.
use encoding_rs::Encoding;

/// Decode working files with the same policy as index and historical blobs.
pub fn read_source(path: impl AsRef<std::path::Path>) -> std::io::Result<String> {
    std::fs::read(path).map(decode)
}

pub(crate) fn decode(bytes: Vec<u8>) -> String {
    if let Some((encoding, size)) = Encoding::for_bom(&bytes) {
        return encoding
            .decode_without_bom_handling(&bytes[size..])
            .0
            .into_owned();
    }
    let bytes = match String::from_utf8(bytes) {
        Ok(s) => return s,
        Err(e) => e.into_bytes(),
    };
    // Legacy Python sources can declare an encoding on line 1 or 2.
    for line in bytes.split(|b| *b == b'\n').take(2) {
        let line = String::from_utf8_lossy(line);
        let Some(comment) = line.trim_start().strip_prefix('#') else {
            continue;
        };
        let Some((_, rest)) = comment.split_once("coding") else {
            continue;
        };
        let Some(label) = rest.trim_start().strip_prefix([':', '=']) else {
            continue;
        };
        let name = label
            .trim_start()
            .split(|c: char| !(c.is_ascii_alphanumeric() || "-_.".contains(c)))
            .next()
            .unwrap_or("");
        let normalized = name.replace('_', "-");
        if matches!(
            normalized.to_ascii_lowercase().as_str(),
            "latin-1" | "latin1" | "iso-8859-1"
        ) {
            return bytes.iter().copied().map(char::from).collect();
        }
        if let Some(encoding) = Encoding::for_label(normalized.as_bytes()) {
            return encoding.decode_without_bom_handling(&bytes).0.into_owned();
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_and_malformed_fixtures_still_have_readable_identifiers() {
        assert_eq!(
            decode(b"# coding: latin-1\ncaf\xe9".to_vec()),
            "# coding: latin-1\ncafé"
        );
        assert!(decode(
            b"#!/usr/bin/python\n# -*- encoding: koi8-r -*-\n\xd4\xc5\xd3\xd4".to_vec()
        )
        .ends_with("тест"));
        assert_eq!(decode(vec![255, 254, 65, 0]), "A");
        assert!(decode(b"\xff\nfoo()".to_vec()).ends_with("foo()"));
    }
}
