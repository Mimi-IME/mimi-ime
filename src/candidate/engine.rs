use std::io;
use std::path::Path;

use super::dictionary::{Dictionary, normalize_text};
use super::model::Candidate;
use super::ranking::{rank_candidates, score_candidate};
use super::trie::Trie;

/// Coordinates dictionary lookup, prefix search, and baseline ranking.
#[derive(Debug)]
pub struct CandidateEngine {
    dictionary: Dictionary,
    trie: Trie,
}

impl CandidateEngine {
    pub fn new(dictionary: Dictionary) -> Self {
        let mut trie = Trie::new();

        for (word_id, entry) in dictionary.entries().iter().enumerate() {
            trie.insert(&entry.normalized, word_id);
        }

        Self { dictionary, trie }
    }

    pub fn load(path: impl AsRef<Path>) -> io::Result<Self> {
        let dictionary = Dictionary::load(path)?;
        Ok(Self::new(dictionary))
    }

    /// Suggest dictionary entries beginning with `query`.
    ///
    /// An empty/whitespace-only query returns no suggestions. `limit` is
    /// applied after ranking. A trailing space is retained so phrase queries
    /// such as "xin " can match entries such as "xin chào".
    pub fn suggest(&self, query: &str, limit: usize) -> Vec<Candidate> {
        if query.trim().is_empty() || limit == 0 {
            return Vec::new();
        }

        let normalized_query = normalize_text(query);
        let word_ids = self.trie.prefix_search(&normalized_query);

        let mut candidates = word_ids
            .into_iter()
            .filter_map(|word_id| self.dictionary.entries().get(word_id))
            .map(|entry| {
                Candidate::new(
                    entry.text.clone(),
                    score_candidate(&entry.normalized, &normalized_query),
                )
            })
            .collect::<Vec<_>>();

        rank_candidates(&mut candidates);
        candidates.truncate(limit);
        candidates
    }

    pub fn dictionary_len(&self) -> usize {
        self.dictionary.len()
    }
}

#[cfg(test)]
mod tests {
    use super::CandidateEngine;
    use crate::candidate::dictionary::Dictionary;

    #[test]
    fn suggests_words_and_phrases_for_prefix() {
        let dictionary = Dictionary::from_text("xin\nxin chào\nxin lỗi\nchào bạn\n");
        let engine = CandidateEngine::new(dictionary);

        let candidates = engine.suggest("xin", 10);
        let texts = candidates
            .iter()
            .map(|candidate| candidate.text.as_str())
            .collect::<Vec<_>>();

        assert_eq!(texts, vec!["xin", "xin chào", "xin lỗi"]);
    }

    #[test]
    fn query_is_case_insensitive_and_unicode_normalized() {
        let dictionary = Dictionary::from_text("điện thoại\nđiều hòa\n");
        let engine = CandidateEngine::new(dictionary);

        assert_eq!(engine.suggest("ĐIỆN", 5)[0].text, "điện thoại");
        assert_eq!(
            engine.suggest("đie\u{323}\u{302}n", 5)[0].text,
            "điện thoại"
        );
    }

    #[test]
    fn keeps_trailing_space_for_phrase_completion() {
        let dictionary = Dictionary::from_text("xin\nxin chào\nxin lỗi\n");
        let engine = CandidateEngine::new(dictionary);

        let candidates = engine.suggest("xin ", 5);
        let texts = candidates
            .iter()
            .map(|candidate| candidate.text.as_str())
            .collect::<Vec<_>>();

        assert_eq!(texts, vec!["xin chào", "xin lỗi"]);
    }

    #[test]
    fn respects_candidate_limit_and_empty_queries() {
        let dictionary = Dictionary::from_text("xin\nxin chào\nxin lỗi\n");
        let engine = CandidateEngine::new(dictionary);

        assert_eq!(engine.suggest("xin", 1).len(), 1);
        assert!(engine.suggest("", 10).is_empty());
        assert!(engine.suggest("   ", 10).is_empty());
        assert!(engine.suggest("xin", 0).is_empty());
    }
}
