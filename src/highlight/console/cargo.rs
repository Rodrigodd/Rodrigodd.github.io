//! The output of cargo: status lines (like `   Compiling foo`) and
//! diagnostics, with the colors cargo uses in a terminal. Other lines are
//! printed by the program cargo runs (like `cargo objdump`), so they are
//! highlighted by its highlighter, if any.

use super::{GREEN, Output, Plain, rustc, status};
use crate::highlight::tokens::Tokens;

pub struct Cargo {
    inner: Box<dyn Output>,
}

impl Cargo {
    pub fn new(inner: Option<Box<dyn Output>>) -> Self {
        Cargo {
            inner: inner.unwrap_or(Box::new(Plain)),
        }
    }
}

impl Output for Cargo {
    fn line(&mut self, line: &str, tokens: &mut Tokens) {
        // Cargo right-aligns its status words to 12 columns.
        if let Some((word, rest)) = status(line, 12) {
            tokens.class(GREEN, word);
            tokens.plain(rest);
        } else if !rustc::diagnostic(line, false, tokens) {
            self.inner.line(line, tokens);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_highlight as highlight;

    #[test]
    fn highlights_status_lines() {
        let html = highlight(
            "$ cargo new foo --lib\n    \
             Creating library `foo` package\n\
             note: see more `Cargo.toml` keys\n\
             $ cargo run -p bar -- programs/factor.bf\n    \
             Finished dev [unoptimized + debuginfo] target(s) in 0.03s\n     \
             Running `target/debug/bar programs/factor.bf`\n\
             123456\n",
        );
        assert!(
            html.contains(
                "<span class=\"term-bold term-green\">    Creating</span> library `foo` package"
            ),
            "{html}"
        );
        assert!(
            html.contains(
                "<span class=\"term-bold term-green\">note</span>\
                 <span class=\"term-bold\">:</span> see more"
            ),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"term-bold term-green\">     Running</span>"),
            "{html}"
        );
        assert!(
            html.ends_with("`\n123456\n"),
            "output of the program is plain: {html}"
        );
    }
}
