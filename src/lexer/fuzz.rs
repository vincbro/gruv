use proptest::prelude::*;

use super::TokenKind;

proptest! {
    #[test]
    fn any_text_lexes_or_errors(source in "\\PC*") {
        if let Ok(tokens) = super::lex(&source) {
            let ends = tokens.iter().filter(|token| token.kind == TokenKind::End).count();
            prop_assert_eq!(ends, 1);
        }
    }
}
