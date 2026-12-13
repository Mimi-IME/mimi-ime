/// A suggestion returned by the Vietnamese candidate engine.
///
/// `text` is both the text shown to the user and the text committed to the
/// application in this first implementation. More fields can be added later
/// when MimiIME introduces other candidate sources.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub text: String,
    pub score: i32,
}

impl Candidate {
    pub fn new(text: impl Into<String>, score: i32) -> Self {
        Self {
            text: text.into(),
            score,
        }
    }
}
