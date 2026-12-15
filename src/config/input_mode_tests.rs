use super::{InputMode};

fn transform(mode: InputMode, input: &str) -> String {
    let transformer = mode.get_transformer();
    let mut output = String::new();

    transformer.transform(input.chars().collect(), &mut output);

    output
}

#[test]
fn telex_transforms_basic_vowels_and_tone() {
    let cases = [
        ("aa", "â"),
        ("aas", "ấ"),
        ("oo", "ô"),
        ("oos", "ố"),
        ("aw", "ă"),
        ("aws", "ắ"),
        ("dd", "đ"),
        ("tieengs", "tiếng"),
    ];

    for (input, expected) in cases {
        assert_eq!(
            transform(InputMode::Telex, input),
            expected,
            "Telex input {input:?}"
        );
    }
}

#[test]
fn vni_transforms_basic_vowels_and_tone() {
    let cases = [
        ("a6", "â"),
        ("a61", "ấ"),
        ("o6", "ô"),
        ("o61", "ố"),
        ("d9", "đ"),
    ];

    for (input, expected) in cases {
        assert_eq!(
            transform(InputMode::Vni, input),
            expected,
            "VNI input {input:?}"
        );
    }
}

#[test]
fn english_mode_passes_input_through_unchanged() {
    let input = "aas tieengs a61";

    assert_eq!(transform(InputMode::English, input), input);
}

#[test]
fn continuation_keys_follow_the_selected_mode() {
    assert!(InputMode::Telex.is_valid_continuation('s'));
    assert!(InputMode::Telex.is_valid_continuation('a'));
    assert!(!InputMode::Telex.is_valid_continuation('1'));

    assert!(InputMode::Vni.is_valid_continuation('1'));
    assert!(InputMode::Vni.is_valid_continuation('a'));
    assert!(InputMode::Vni.is_valid_continuation('s'));

    assert!(!InputMode::English.is_valid_continuation('a'));
    assert!(!InputMode::English.is_valid_continuation('1'));
}
