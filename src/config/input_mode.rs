use uvie::{InputMethod, UltraFastViEngine};

pub trait Transformer {
    fn transform(&self, input: Vec<char>, output: &mut String);
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InputMode {
    English,
    Vni,
    Telex,
}

impl InputMode {
    pub fn get_transformer(&self) -> Box<dyn Transformer> {
        match self {
            Self::English => Box::new(EnglishTransformer),
            Self::Vni => Box::new(UvieTransformer {
                method: InputMethod::Vni,
            }),
            Self::Telex => Box::new(UvieTransformer {
                method: InputMethod::Telex,
            }),
        }
    }

    pub fn is_valid_continuation(&self, ch: char) -> bool {
        match self {
            Self::English => false,
            Self::Telex => ch.is_ascii_alphabetic(),
            Self::Vni => ch.is_ascii_alphabetic() || matches!(ch, '1'..='9'),
        }
    }
}

struct EnglishTransformer;

impl Transformer for EnglishTransformer {
    fn transform(&self, input: Vec<char>, output: &mut String) {
        output.extend(input);
    }
}

struct UvieTransformer {
    method: InputMethod,
}

impl Transformer for UvieTransformer {
    fn transform(&self, input: Vec<char>, output: &mut String) {
        let mut engine = UltraFastViEngine::new();
        engine.set_input_method(self.method);

        for ch in input {
            let _ = engine.feed(ch);
        }

        output.push_str(engine.current_composing());
    }
}

#[cfg(test)]
#[path = "input_mode_tests.rs"]
mod tests;
