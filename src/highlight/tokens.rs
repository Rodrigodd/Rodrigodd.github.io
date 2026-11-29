//! A list of highlighted tokens, for the hand-written highlighters, rendered
//! to HTML.

use super::escape_html;

/// The style of a token.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Style {
    /// A tag of arborium, rendered as `<a-{tag}>`, so the highlight themes
    /// apply to it. The tags are listed in arborium-theme's `highlights.rs`.
    Tag(&'static str),
    /// CSS classes, rendered as a `span`. Used for the terminal colors of
    /// `console` blocks (see `sass/main.scss`).
    Class(&'static str),
}

/// A list of tokens, each with an optional style.
#[derive(Default)]
pub struct Tokens(Vec<(Option<Style>, String)>);

impl Tokens {
    /// Push a token, merging it with the previous one if they have the same
    /// style.
    pub fn push_style(&mut self, style: Option<Style>, text: &str) {
        if text.is_empty() {
            return;
        }
        match self.0.last_mut() {
            Some((s, t)) if *s == style => t.push_str(text),
            _ => self.0.push((style, text.to_string())),
        }
    }

    /// Push a token with an optional arborium tag.
    pub fn push(&mut self, tag: Option<&'static str>, text: &str) {
        self.push_style(tag.map(Style::Tag), text);
    }

    /// Push a token with an arborium tag.
    pub fn tag(&mut self, tag: &'static str, text: &str) {
        self.push(Some(tag), text);
    }

    /// Push a token with CSS classes.
    pub fn class(&mut self, class: &'static str, text: &str) {
        self.push_style(Some(Style::Class(class)), text);
    }

    /// Push a token with no style.
    pub fn plain(&mut self, text: &str) {
        self.push_style(None, text);
    }

    pub fn to_html(&self) -> String {
        let mut out = String::new();
        for (style, text) in &self.0 {
            let text = escape_html(text);
            match style {
                Some(Style::Tag(tag)) => out.push_str(&format!("<a-{tag}>{text}</a-{tag}>")),
                Some(Style::Class(class)) => {
                    out.push_str(&format!("<span class=\"{class}\">{text}</span>"))
                }
                None => out.push_str(&text),
            }
        }
        out
    }
}
