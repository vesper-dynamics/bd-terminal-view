//! Safe URL detection on visible terminal rows.
//!
//! Links are detected purely for hover highlighting and explicit user actions
//! (such as `Ctrl+Click` or a context-menu "Open Link" item). Terminal output
//! is treated as untrusted and never opened automatically.

/// A detected URL span within a terminal row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedLink {
    /// Start column (0-based, inclusive).
    pub start_col: u16,
    /// End column (0-based, exclusive).
    pub end_col: u16,
    /// Extracted URL string.
    pub url: String,
}

/// Find an `http://`, `https://`, or `file://` URL covering `col` in `row_text`.
pub fn detect_link_at_col(row_text: &str, col: u16) -> Option<DetectedLink> {
    let target = usize::from(col);
    detect_links_in_row(row_text)
        .into_iter()
        .find(|link| usize::from(link.start_col) <= target && target < usize::from(link.end_col))
}

/// Scan `row_text` for safe web/file URLs (`https://`, `http://`, `file://`).
pub fn detect_links_in_row(row_text: &str) -> Vec<DetectedLink> {
    const PREFIXES: [&str; 3] = ["https://", "http://", "file://"];
    let mut out = Vec::new();
    let mut search_from = 0usize;

    while search_from < row_text.len() {
        let mut next_match: Option<(usize, &str)> = None;
        for prefix in PREFIXES {
            if let Some(rel) = row_text[search_from..].find(prefix) {
                let idx = search_from + rel;
                if next_match.is_none_or(|(best, _)| idx < best) {
                    next_match = Some((idx, prefix));
                }
            }
        }
        let Some((start_byte, prefix)) = next_match else {
            break;
        };

        let mut end_byte = start_byte + prefix.len();
        for (off, ch) in row_text[end_byte..].char_indices() {
            if ch.is_whitespace() || matches!(ch, '"' | '\'' | '<' | '>' | '`') {
                break;
            }
            end_byte = start_byte + prefix.len() + off + ch.len_utf8();
        }

        // Trim common trailing sentence punctuation while keeping balanced parens.
        let mut slice = &row_text[start_byte..end_byte];
        while let Some(last) = slice.chars().last() {
            let trim = match last {
                '.' | ',' | ';' | ':' | '!' | '?' => true,
                ')' => slice.matches(')').count() > slice.matches('(').count(),
                ']' => slice.matches(']').count() > slice.matches('[').count(),
                '}' => slice.matches('}').count() > slice.matches('{').count(),
                _ => false,
            };
            if trim {
                slice = &slice[..slice.len() - last.len_utf8()];
            } else {
                break;
            }
        }

        if slice.len() > prefix.len() {
            let start_col = row_text[..start_byte].chars().count() as u16;
            let len_cols = slice.chars().count() as u16;
            out.push(DetectedLink {
                start_col,
                end_col: start_col.saturating_add(len_cols),
                url: slice.to_string(),
            });
        }
        search_from = end_byte.max(start_byte + prefix.len());
    }

    out
}

/// Validate that a link URI uses a safe scheme before opening externally.
pub fn is_safe_external_uri(uri: &str) -> bool {
    uri.starts_with("https://") || uri.starts_with("http://") || uri.starts_with("file://")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_url_and_trims_punctuation() {
        let row = "See https://example.com/docs/ember_(v1). for details";
        let link = detect_link_at_col(row, 10);
        assert_eq!(
            link.as_ref().map(|l| l.url.as_str()),
            Some("https://example.com/docs/ember_(v1)")
        );
        assert!(is_safe_external_uri("https://example.com"));
        assert!(!is_safe_external_uri("javascript:alert(1)"));
    }
}
