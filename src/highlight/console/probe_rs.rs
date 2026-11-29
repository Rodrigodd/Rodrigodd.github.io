//! The output of probe-rs (and cargo-flash): status and progress lines, like
//! `      Erasing ✔ 100% [####]`, with the colors probe-rs uses in a terminal.

use super::{GREEN, Output, RED, status};
use crate::highlight::tokens::Tokens;

pub struct ProbeRs;

impl Output for ProbeRs {
    fn line(&mut self, line: &str, tokens: &mut Tokens) {
        // probe-rs right-aligns its status words to 13 columns.
        if let Some((word, rest)) = status(line, 13) {
            let color = if word.trim_start() == "Error" {
                RED
            } else {
                GREEN
            };
            tokens.class(color, word);
            tokens.plain(rest);
        } else if let Some(rest) = line.strip_prefix("Error:") {
            tokens.class(RED, "Error:");
            tokens.plain(rest);
        } else {
            tokens.plain(line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_highlight as highlight;

    #[test]
    fn highlights_progress() {
        let html = highlight(
            "$ cargo flash\n   \
             Compiling foo v0.1.0\n    \
             Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.74s\n     \
             Finished in 2.42s\n  \
             Programming ✔ 100% [####################]  10.00 KiB @   8.02 KiB/s (took 1s)\n",
        );
        // cargo's status lines, right-aligned to 12 columns.
        assert!(
            html.contains("<span class=\"term-bold term-green\">   Compiling</span>"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"term-bold term-green\">    Finished</span> `dev`"),
            "{html}"
        );
        // probe-rs's, to 13 columns.
        assert!(
            html.contains("<span class=\"term-bold term-green\">     Finished</span> in 2.42s"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"term-bold term-green\">  Programming</span> ✔ 100%"),
            "{html}"
        );
    }

    #[test]
    fn info_is_plain() {
        let html = highlight("$ probe-rs info\nDetected chip: PIC32CM6408PL10048\n");
        assert!(
            html.ends_with("\nDetected chip: PIC32CM6408PL10048\n"),
            "{html}"
        );
    }
}
