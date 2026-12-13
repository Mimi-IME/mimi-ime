use super::model::Candidate;

/// Exact matches are shown before longer prefix matches.
///
/// The dictionary does not provide frequency data, so this baseline does not
/// pretend to know which Vietnamese words are more popular. Stable sorting
/// preserves the original wordlist order for candidates with equal scores.
pub const EXACT_MATCH_SCORE: i32 = 1_000;
pub const PREFIX_MATCH_SCORE: i32 = 100;

pub fn score_candidate(candidate_text: &str, normalized_query: &str) -> i32 {
    if candidate_text == normalized_query {
        EXACT_MATCH_SCORE
    } else {
        PREFIX_MATCH_SCORE
    }
}

pub fn rank_candidates(candidates: &mut [Candidate]) {
    candidates.sort_by(|left, right| right.score.cmp(&left.score));
}

#[cfg(test)]
mod tests {
    use super::{EXACT_MATCH_SCORE, PREFIX_MATCH_SCORE, rank_candidates};
    use crate::candidate::model::Candidate;

    #[test]
    fn exact_match_is_ranked_first_and_ties_keep_source_order() {
        let mut candidates = vec![
            Candidate::new("xin chào", PREFIX_MATCH_SCORE),
            Candidate::new("xin", EXACT_MATCH_SCORE),
            Candidate::new("xin lỗi", PREFIX_MATCH_SCORE),
        ];

        rank_candidates(&mut candidates);

        assert_eq!(candidates[0].text, "xin");
        assert_eq!(candidates[1].text, "xin chào");
        assert_eq!(candidates[2].text, "xin lỗi");
    }
}
