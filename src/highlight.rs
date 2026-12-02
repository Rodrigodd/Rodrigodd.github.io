//! Syntax highlighting of code blocks, using arborium (tree-sitter grammars).
//!
//! Languages are enabled by the `lang-*` features of arborium in Cargo.toml.
//! Languages that arborium doesn't ship may have a vendored tree-sitter grammar
//! in `grammars/` (registered here, like `linkerscript.rs`), or a built-in
//! grammar with extra queries (like `rust.rs`, for inline assembly), or a hand-written
//! highlighter in `fallback.rs` (like `console.rs`, for terminal sessions);
//! code in other languages is rendered as plain text.

mod console;
mod fallback;
mod linkerscript;
mod rust;
mod tokens;

use std::sync::{Arc, LazyLock, Mutex};

use anyhow::Result;
use arborium::theme::{Theme, builtin};
use arborium::{GrammarStore, Highlighter};

static HIGHLIGHTER: LazyLock<Mutex<Highlighter>> = LazyLock::new(|| {
    let store = Arc::new(GrammarStore::new());
    let grammar = linkerscript::grammar().expect("compiling linkerscript grammar");
    let grammar = Arc::new(grammar);
    for name in linkerscript::NAMES {
        store.insert(*name, grammar.clone());
    }
    let rust = rust::grammar().expect("compiling rust grammar");
    store.insert("rust", Arc::new(rust));
    Mutex::new(Highlighter::with_store(store))
});

pub fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// Highlight `code` as HTML, or escape it if the language is not supported.
pub fn highlight(lang: &str, code: &str) -> String {
    if lang.is_empty() {
        return escape_html(code);
    }
    if let Some(html) = fallback::highlight(lang, code) {
        return html;
    }
    match HIGHLIGHTER.lock().unwrap().highlight(lang, code) {
        Ok(html) => html,
        Err(_) => escape_html(code),
    }
}

/// The CSS for the highlighted code, with a light and a dark theme following
/// the system preference, in the given output style.
pub fn css(style: grass::OutputStyle) -> Result<String> {
    let light = theme_css(&builtin::github_light());
    let dark = theme_css(&builtin::github_dark());
    // The themes use CSS nesting; compile them to plain CSS.
    let scss = format!("{light}\n@media (prefers-color-scheme: dark) {{\n{dark}\n}}\n");
    grass::from_string(scss, &grass::Options::default().style(style))
        .map_err(|e| anyhow::anyhow!("compiling highlight css: {e}"))
}

/// The CSS of a theme for code blocks, plus its base colors as variables on
/// `:root`, for styling other elements to match the code blocks (like the
/// headers of code blocks in `sass/main.scss`):
///
/// - `--code-bg`: the background of code blocks;
/// - `--code-fg`: the default text color.
fn theme_css(theme: &Theme) -> String {
    let mut vars = String::new();
    if let Some(bg) = &theme.background {
        vars += &format!("  --code-bg: {};\n", bg.to_hex());
    }
    if let Some(fg) = &theme.foreground {
        vars += &format!("  --code-fg: {};\n", fg.to_hex());
    }
    format!(":root {{\n{vars}}}\n{}", theme.to_css("pre > code"))
}
