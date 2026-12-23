use proptest::prelude::*;

use crate::{lexer, parser};

proptest! {
    #[test]
    fn any_body_checks_or_errors(body in parser::fuzz::statement_soup()) {
        let source = format!(
            "struct Point {{ x: @mut i32, y: @i32 }} Point has Copy;
             proc f(p: &mut Point, q: @Point) {{ }}
             raw {{ #include <stdlib.h> }}
             raw proc g(a: i32, p: &Point) i32 {{ return a + p->x; }}
             raw proc h() *c::void {{ return malloc(1); }}
             raw proc release(p: *c::void) {{ free(p); }}
             proc main() {{ {body} }}"
        );
        let module = parser::parse(&lexer::lex(&source).unwrap()).unwrap();
        let declarations = super::declare(&[("main", &module)]).unwrap();
        drop(super::procs("main", &module, &declarations));
    }
}
