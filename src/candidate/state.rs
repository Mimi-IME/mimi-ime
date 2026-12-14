use super::model::Candidate;

/// UI-independent state for navigating the currently displayed candidates.
#[derive(Debug, Clone, Default)]
pub struct CandidateState {
    candidates: Vec<Candidate>,
    selected_index: usize,
    manually_selected: bool,
}

impl CandidateState {
    pub fn set_candidates(&mut self, candidates: Vec<Candidate>) {
        self.candidates = candidates;
        self.selected_index = 0;
        self.manually_selected = false;
    }

    pub fn candidates(&self) -> &[Candidate] {
        &self.candidates
    }

    pub fn selected(&self) -> Option<&Candidate> {
        self.candidates.get(self.selected_index)
    }

    pub fn selected_index(&self) -> Option<usize> {
        (!self.candidates.is_empty()).then_some(self.selected_index)
    }

    /// Whether the user explicitly navigated to a candidate.
    ///
    /// The first candidate is only a visual default; it must not silently
    /// replace the text the user typed until they choose a suggestion.
    pub fn manually_selected(&self) -> bool {
        self.manually_selected
    }

    /// Move to the next candidate, wrapping from the last to the first.
    pub fn next(&mut self) {
        if !self.candidates.is_empty() {
            self.selected_index = (self.selected_index + 1) % self.candidates.len();
            self.manually_selected = true;
        }
    }

    /// Move to the previous candidate, wrapping from the first to the last.
    pub fn previous(&mut self) {
        if !self.candidates.is_empty() {
            self.selected_index = if self.selected_index == 0 {
                self.candidates.len() - 1
            } else {
                self.selected_index - 1
            };
            self.manually_selected = true;
        }
    }

    /// Select an explicit index. Returns false when the index is out of range.
    pub fn select(&mut self, index: usize) -> bool {
        if index >= self.candidates.len() {
            return false;
        }

        self.selected_index = index;
        self.manually_selected = true;
        true
    }

    pub fn clear(&mut self) {
        self.candidates.clear();
        self.selected_index = 0;
        self.manually_selected = false;
    }

    pub fn len(&self) -> usize {
        self.candidates.len()
    }

    pub fn is_empty(&self) -> bool {
        self.candidates.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::CandidateState;
    use crate::candidate::model::Candidate;

    fn sample_candidates() -> Vec<Candidate> {
        vec![
            Candidate::new("xin", 1_000),
            Candidate::new("xin chào", 100),
            Candidate::new("xin lỗi", 100),
        ]
    }

    #[test]
    fn starts_with_first_candidate_and_cycles_forward() {
        let mut state = CandidateState::default();
        state.set_candidates(sample_candidates());

        assert_eq!(
            state.selected().map(|candidate| candidate.text.as_str()),
            Some("xin")
        );
        state.next();
        assert_eq!(
            state.selected().map(|candidate| candidate.text.as_str()),
            Some("xin chào")
        );
        state.next();
        state.next();
        assert_eq!(
            state.selected().map(|candidate| candidate.text.as_str()),
            Some("xin")
        );
    }

    #[test]
    fn cycles_backward_and_selects_explicit_index() {
        let mut state = CandidateState::default();
        state.set_candidates(sample_candidates());

        state.previous();
        assert_eq!(
            state.selected().map(|candidate| candidate.text.as_str()),
            Some("xin lỗi")
        );
        assert!(state.select(1));
        assert_eq!(state.selected_index(), Some(1));
        assert!(!state.select(99));
    }

    #[test]
    fn empty_state_is_safe() {
        let mut state = CandidateState::default();

        state.next();
        state.previous();
        assert!(state.selected().is_none());
        assert_eq!(state.selected_index(), None);
        assert!(state.is_empty());
    }

    #[test]
    fn replacing_candidates_resets_selection() {
        let mut state = CandidateState::default();
        state.set_candidates(sample_candidates());
        state.select(2);
        state.set_candidates(vec![Candidate::new("chào", 100)]);

        assert_eq!(state.selected_index(), Some(0));
        assert!(!state.manually_selected());
        assert_eq!(
            state.selected().map(|candidate| candidate.text.as_str()),
            Some("chào")
        );
    }
}

#[cfg(test)]
mod selection_tests {
    use super::CandidateState;
    use crate::candidate::model::Candidate;

    #[test]
    fn navigation_marks_candidate_as_explicitly_selected() {
        let mut state = CandidateState::default();
        state.set_candidates(vec![
            Candidate::new("xin", 1_000),
            Candidate::new("xin chào", 100),
        ]);

        assert!(!state.manually_selected());
        state.next();
        assert!(state.manually_selected());
        assert_eq!(
            state.selected().map(|candidate| candidate.text.as_str()),
            Some("xin chào")
        );

        state.clear();
        assert!(!state.manually_selected());
    }
}
