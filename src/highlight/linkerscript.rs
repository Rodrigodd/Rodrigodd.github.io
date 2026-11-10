//! Linker script grammar, vendored in `grammars/linkerscript` because arborium
//! doesn't ship one. The C parser is compiled by `build.rs`.

use arborium::advanced::{CompiledGrammar, GrammarConfig, GrammarError};
use tree_sitter_language::LanguageFn;

unsafe extern "C" {
    fn tree_sitter_linkerscript() -> *const ();
}

/// Code block languages that are highlighted as linker scripts.
pub const NAMES: &[&str] = &["linkerscript", "ld", "lds"];

pub fn grammar() -> Result<CompiledGrammar, GrammarError> {
    let language = unsafe { LanguageFn::from_raw(tree_sitter_linkerscript) };
    CompiledGrammar::new(GrammarConfig {
        language: language.into(),
        highlights_query: include_str!("../../grammars/linkerscript/highlights.scm"),
        injections_query: "",
        locals_query: "",
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn highlights_linker_script() {
        let code = "MEMORY {\n    FLASH (rx) : ORIGIN = 0x0C000000, LENGTH = 64K\n}\n\
                    SECTIONS {\n    .text : { *(.text) } > FLASH\n}\n\
                    /* a comment */\nbss_start = ADDR(.bss);\n";
        let html = super::super::highlight("linkerscript", code);
        assert!(html.contains("<a-c>/* a comment */</a-c>"), "{html}");
        assert!(html.contains("<a-k>MEMORY</a-k>"), "{html}");
        assert!(html.contains("<a-k>SECTIONS</a-k>"), "{html}");
        assert!(html.contains("FLASH"), "{html}");
        assert!(
            !html.contains("<a-co>bss_start</a-co>"),
            "lowercase symbol is not a constant: {html}"
        );
    }
}
