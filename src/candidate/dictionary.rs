use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;

use unicode_normalization::UnicodeNormalization;

/// One entry in the source dictionary.
///
/// The original spelling is retained for display/commit. `normalized` is used
/// only for case-insensitive, canonical-Unicode matching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictionaryEntry {
    pub text: String,
    pub(crate) normalized: String,
}

#[derive(Debug, Clone, Default)]
pub struct Dictionary {
    entries: Vec<DictionaryEntry>,
}

impl Dictionary {
    /// Load a UTF-8, one-entry-per-line dictionary file.
    pub fn load(path: impl AsRef<Path>) -> io::Result<Self> {
        let contents = fs::read_to_string(path)?;
        Ok(Self::from_text(&contents))
    }

    /// Build a dictionary from UTF-8 text. Blank lines are ignored and
    /// duplicate entries are removed while preserving the first occurrence.
    pub fn from_text(contents: &str) -> Self {
        let mut entries = Vec::new();
        let mut seen = HashSet::new();

        for line in contents.lines() {
            let word = line.trim().trim_start_matches('\u{feff}');
            if word.is_empty() {
                continue;
            }

            let normalized = normalize_text(word);
            if normalized.is_empty() || !seen.insert(normalized.clone()) {
                continue;
            }

            entries.push(DictionaryEntry {
                text: word.to_owned(),
                normalized,
            });
        }

        Self { entries }
    }

    pub fn entries(&self) -> &[DictionaryEntry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Normalize text for lookup without removing Vietnamese tone marks.
///
/// NFC makes canonically equivalent Unicode strings compare equally; lower-
/// casing makes lookup case-insensitive. Whitespace is intentionally not
/// trimmed here because a trailing space can be meaningful for phrase lookup.
pub fn normalize_text(input: &str) -> String {
    input
        .chars()
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .nfc()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Dictionary, normalize_text};

    #[test]
    fn loads_words_and_phrases() {
        let dictionary = Dictionary::from_text("xin\nxin chào\nchào bạn\n");

        assert_eq!(dictionary.len(), 3);
        assert_eq!(dictionary.entries()[0].text, "xin");
        assert_eq!(dictionary.entries()[1].text, "xin chào");
    }

    #[test]
    fn ignores_blank_lines_and_deduplicates_case_insensitively() {
        let dictionary = Dictionary::from_text("\nxin\nXin\n  xin chào  \n");

        assert_eq!(dictionary.len(), 2);
        assert_eq!(dictionary.entries()[0].text, "xin");
        assert_eq!(dictionary.entries()[1].text, "xin chào");
    }

    #[test]
    fn unicode_normalization_keeps_vietnamese_diacritics() {
        // The second string uses a decomposed combining acute accent.
        let composed = "thú";
        let decomposed = "thu\u{301}";

        assert_eq!(normalize_text(composed), normalize_text(decomposed));
        assert_ne!(normalize_text("ma"), normalize_text("má"));
    }

    #[test]
    fn lowercases_vietnamese_and_latin_text() {
        assert_eq!(normalize_text("ĐIỆN Biên"), "điện biên");
    }
}
