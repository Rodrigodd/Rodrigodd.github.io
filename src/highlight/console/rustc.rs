//! The output of rustc: diagnostics, with the colors rustc uses in a terminal.

use super::{BLUE, BOLD, CYAN, GREEN, Output, RED, YELLOW};
use crate::highlight::tokens::Tokens;

pub struct Rustc;

impl Output for Rustc {
    fn line(&mut self, line: &str, tokens: &mut Tokens) {
        if !diagnostic(line, true, tokens) {
            tokens.plain(line);
        }
    }
}

/// The levels of diagnostics, with their colors.
const LEVELS: &[(&str, &str)] = &[
    ("error", RED),
    ("warning", YELLOW),
    ("note", GREEN),
    ("help", CYAN),
];

/// Highlight a line of a diagnostic, like `error[E0308]: mismatched types`, or
/// the lines that point to the code, like ` --> src/main.rs:2:5` or `  |`.
/// Returns `false` if `line` is not part of a diagnostic.
///
/// rustc prints the message in bold, but cargo doesn't, so that is given by
/// `bold_message`.
pub fn diagnostic(line: &str, bold_message: bool, tokens: &mut Tokens) -> bool {
    for (level, color) in LEVELS {
        let Some(rest) = line.strip_prefix(level) else {
            continue;
        };
        // An error code, like `[E0308]`.
        let code_len = match rest.strip_prefix('[') {
            Some(code) => code.find(']').map_or(0, |i| i + 2),
            None => 0,
        };
        let (code, rest) = rest.split_at(code_len);
        if !rest.starts_with(':') {
            continue;
        }
        tokens.class(color, level);
        tokens.class(color, code);
        if bold_message {
            tokens.class(BOLD, rest);
        } else {
            tokens.class(BOLD, ":");
            tokens.plain(&rest[1..]);
        }
        return true;
    }

    let trimmed = line.trim_start();
    let indent = &line[..line.len() - trimmed.len()];
    if let Some(rest) = trimmed
        .strip_prefix("-->")
        .or_else(|| trimmed.strip_prefix(":::"))
    {
        // The location of the code: ` --> src/main.rs:2:5`.
        tokens.plain(indent);
        tokens.class(BLUE, &trimmed[..3]);
        tokens.plain(rest);
        return true;
    }
    if let Some(rest) = trimmed.strip_prefix("= ") {
        // A note attached to the code: `  = note: ...`.
        tokens.plain(indent);
        tokens.class(BLUE, "=");
        tokens.plain(" ");
        match rest.split_once(':') {
            Some((label, rest)) if LEVELS.iter().any(|(l, _)| *l == label) => {
                tokens.class(BOLD, label);
                tokens.class(BOLD, ":");
                tokens.plain(rest);
            }
            _ => tokens.plain(rest),
        }
        return true;
    }
    // The gutter of the code: `12 |     let x = 1;` or `   |`.
    if let Some(bar) = line.find('|')
        && line[..bar].bytes().all(|b| b == b' ' || b.is_ascii_digit())
        && line[..bar].ends_with(' ')
    {
        tokens.class(BLUE, &line[..=bar]);
        tokens.plain(&line[bar + 1..]);
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::super::test_highlight as highlight;

    #[test]
    fn highlights_diagnostics() {
        let html = highlight(
            "$ rustc --crate-type=staticlib write.rs --print=native-static-libs\n\
             note: native-static-libs: -lgcc_s -lc\n\
             error[E0308]: mismatched types\n \
             --> src/main.rs:2:5\n  \
             |\n\
             2 |     1\n  \
             = note: expected `()`\n",
        );
        assert!(
            html.contains(
                "<span class=\"term-bold term-green\">note</span>\
                 <span class=\"term-bold\">: native-static-libs: -lgcc_s -lc</span>"
            ),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"term-bold term-red\">error[E0308]</span>"),
            "{html}"
        );
        assert!(
            html.contains(" <span class=\"term-bold term-blue\">--&gt;</span> src/main.rs"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"term-bold term-blue\">2 |</span>     1"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"term-bold term-blue\">=</span> <span class=\"term-bold\">note:</span>"),
            "{html}"
        );
    }
}
