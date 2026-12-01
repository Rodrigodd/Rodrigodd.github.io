//! Rust grammar, registered with an extra injection query that highlights the
//! template strings of inline assembly macros (`asm!`, `global_asm!` and
//! `naked_asm!`) as assembly.

use arborium::advanced::{CompiledGrammar, GrammarConfig, GrammarError};
use arborium::lang_rust;

/// Injects the string literals of inline assembly macros as `asm`. Each string
/// is parsed on its own, which matches how they are usually written (one
/// instruction per string, or a single raw string).
const ASM_INJECTIONS_QUERY: &str = r#"
((macro_invocation
   macro: [
     (identifier) @_macro
     (scoped_identifier name: (identifier) @_macro)
   ]
   (token_tree
     [
       (string_literal (string_content) @injection.content)
       (raw_string_literal (string_content) @injection.content)
     ]))
 (#match? @_macro "^(asm|global_asm|naked_asm)$")
 (#set! injection.language "asm"))
"#;

pub fn grammar() -> Result<CompiledGrammar, GrammarError> {
    let injections_query = format!("{}\n{ASM_INJECTIONS_QUERY}", lang_rust::INJECTIONS_QUERY);
    CompiledGrammar::new(GrammarConfig {
        language: lang_rust::language().into(),
        highlights_query: lang_rust::HIGHLIGHTS_QUERY,
        injections_query: &injections_query,
        locals_query: lang_rust::LOCALS_QUERY,
    })
}

#[cfg(test)]
mod tests {
    use super::super::highlight;

    #[test]
    fn highlights_inline_asm() {
        let code = "fn f() {\n    unsafe {\n        core::arch::asm!(\n            \"2:\",\n            \
                    \"subs {count}, #1\",\n            \"bne 2b\",\n            \
                    count = inout(reg) count => _,\n        );\n    }\n}\n";
        let html = highlight("rust", code);
        println!("{html}");
        // The mnemonics are highlighted inside the strings.
        assert!(html.contains(">subs<"), "{html}");
        assert!(html.contains(">bne<"), "{html}");
    }

    #[test]
    fn highlights_global_asm() {
        let code = "core::arch::global_asm! {\n    r#\"\n.global _start\n_start:\n    \
                    ldr r0, =0x20000000\n\"#\n}\n";
        let html = highlight("rust", code);
        println!("{html}");
        assert!(html.contains(">ldr<"), "{html}");
    }

    #[test]
    fn leaves_other_macro_strings_alone() {
        let html = highlight("rust", "println!(\"mov r0, r1\");\n");
        assert!(!html.contains(">mov<"), "{html}");
    }
}
