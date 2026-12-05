//! Markdown to HTML, using comrak.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::{self, Write as _};

use anyhow::{Result, bail};
use comrak::adapters::SyntaxHighlighterAdapter;
use comrak::nodes::{AstNode, NodeHtmlBlock, NodeValue};
use comrak::options::Plugins;
use comrak::{Arena, Options, create_formatter, parse_document};

use crate::code_source::{self, Block, Origin, Repo};
use crate::content::Footnotes;
use crate::diagnostic::Diagnostic;
use crate::footnotes;
use crate::highlight::{escape_html, highlight};
use crate::run_console;

/// Resolves a link to another Markdown file (e.g. `2022-10-16-bf_compiler-part1.md`)
/// into its URL.
pub type LinkResolver<'a> = &'a dyn Fn(&str) -> Option<String>;

pub struct Rendered {
    pub html: String,
    /// The plain text of the first paragraph, used for descriptions and feed summaries.
    pub excerpt: String,
    /// Warnings about the Markdown, e.g. code blocks that don't match their
    /// `source`.
    pub diagnostics: Vec<Diagnostic>,
}

/// Where the `source` attribute of code blocks points to (see
/// [`code_source`]).
#[derive(Default)]
pub struct CodeSources<'a> {
    /// The repository named by the `source` of the front matter.
    pub repo: Option<&'a Repo>,
    /// The file being rendered, for pointing warnings at it.
    pub origin: Option<Origin<'a>>,
}

pub fn render(
    markdown: &str,
    resolve_link: LinkResolver,
    sources: &CodeSources,
    footnotes: Footnotes,
) -> Result<Rendered> {
    let mut options = Options::default();
    options.extension.table = true;
    options.extension.footnotes = true;
    // Keep footnote definitions where they are written (see `footnotes.rs`).
    options.parse.leave_footnote_definitions = footnotes != Footnotes::Bottom;
    options.extension.strikethrough = true;
    // Give headings an id and an anchor link (styled in sass/main.scss).
    options.extension.header_id_prefix = Some(String::new());
    options.parse.smart = true;
    // Allow raw HTML in posts.
    options.render.r#unsafe = true;

    let arena = Arena::new();
    let root = parse_document(&arena, markdown, &options);

    // Resolve links to other Markdown files.
    let mut broken = Vec::new();
    for node in root.descendants() {
        if let NodeValue::Link(link) | NodeValue::Image(link) = &mut node.data_mut().value
            && let Some(url) = resolve_md_link(&link.url, resolve_link)
        {
            match url {
                Some(url) => link.url = url,
                None => broken.push(link.url.clone()),
            }
        }
    }
    if !broken.is_empty() {
        bail!("broken links: {}", broken.join(", "));
    }

    // Render code blocks with attributes: a header with the file path for
    // `source`, and a button to expand the block for `collapse`.
    let code_blocks: Vec<_> = root
        .descendants()
        .filter(|n| matches!(n.data().value, NodeValue::CodeBlock(_)))
        .collect();
    let mut diagnostics = Vec::new();
    for node in code_blocks {
        render_code_block(node, sources, &mut diagnostics);
    }

    footnotes::place(
        &arena,
        root,
        footnotes,
        sources.origin.as_ref(),
        &mut diagnostics,
    );

    let excerpt = root
        .children()
        .find(|n| matches!(n.data().value, NodeValue::Paragraph))
        .map(|n| {
            n.collect_text()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();

    let mut plugins = Plugins::default();
    plugins.render.codefence_syntax_highlighter = Some(&Highlighter);
    let mut html = String::new();
    Formatter::format_document_with_plugins(root, &options, &mut html, &plugins)?;
    Ok(Rendered {
        html,
        excerpt,
        diagnostics,
    })
}

/// Render the code block `node` as HTML if its info string has attributes
/// that need more than what comrak renders:
///
/// - `source` (e.g. ```` ```rust source="src/main.rs" ````): a header above
///   the code with the file path.
/// - `collapse` (e.g. ```` ```rust collapse ````): the block has a limited
///   height, scrolling vertically, and a button below the code expands it to
///   its full height. The button is a `label` wrapping a hidden checkbox, so
///   it works without JavaScript.
///
/// The header, the `pre` and the button are wrapped in a `div.code-block`,
/// with the class `code-collapse` for `collapse` (see `sass/main.scss`).
///
/// In `console` blocks, hidden commands (`# $ cmd`, see `run_console.rs`) are
/// removed, and `source` names the directory the commands run in, so it
/// doesn't add a header.
fn render_code_block(node: &AstNode, sources: &CodeSources, diagnostics: &mut Vec<Diagnostic>) {
    let mut data = node.data_mut();
    let fence_line = data.sourcepos.start.line;
    let NodeValue::CodeBlock(block) = &mut data.value else {
        return;
    };
    if parse_info(&block.info).0 == "console" {
        block.literal = run_console::strip_hidden(&block.literal);
    }
    let NodeValue::CodeBlock(block) = &data.value else {
        return;
    };
    let (lang, attrs) = parse_info(&block.info);
    let attr = |name: &str| attrs.iter().find(|(k, _)| *k == name).map(|(_, v)| *v);
    let source = attr("source").filter(|_| lang != "console");
    let collapse = attr("collapse").is_some();
    if source.is_none() && !collapse {
        return;
    }

    let header = source.map(|source| {
        let header = code_source::resolve(
            &Block {
                source,
                lines: attr("lines"),
                code: &block.literal,
                fence_line,
            },
            sources.repo,
            sources.origin.as_ref(),
            diagnostics,
        );
        let path = escape_html(&header.path);
        match &header.url {
            Some(url) => format!("<a href=\"{}\">{path}</a>", escape_html(url)),
            None => format!("<span>{path}</span>"),
        }
    });

    // Like comrak renders code blocks (see `Highlighter` below).
    let class = if lang.is_empty() {
        String::new()
    } else {
        format!(" class=\"language-{}\"", escape_html(lang))
    };
    let code = highlight(lang, &block.literal);
    let header = header
        .map(|title| format!("<div class=\"code-header\">{title}</div>"))
        .unwrap_or_default();
    let (classes, button) = if collapse {
        (
            "code-block code-collapse",
            "<label class=\"code-collapse-button\">\
             <input type=\"checkbox\" aria-label=\"Expand code\"></label>",
        )
    } else {
        ("code-block", "")
    };
    let mut html = format!(
        "<div class=\"{classes}\">{header}<pre><code{class}>{code}</code></pre>{button}</div>"
    );
    html.push('\n');
    data.value = NodeValue::HtmlBlock(NodeHtmlBlock {
        block_type: 6,
        literal: html,
    });
}

/// Split the info string of a code block into its language and its
/// attributes, e.g. `rust source="src/main.rs" lines=1-3 collapse`. An
/// attribute without a value, like `collapse`, has an empty value.
pub fn parse_info(info: &str) -> (&str, Vec<(&str, &str)>) {
    let info = info.trim();
    let (lang, mut rest) = info.split_once(char::is_whitespace).unwrap_or((info, ""));
    let mut attrs = Vec::new();
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        let key_end = rest
            .find(|c: char| c == '=' || c.is_whitespace())
            .unwrap_or(rest.len());
        let (key, tail) = rest.split_at(key_end);
        let Some(value) = tail.strip_prefix('=') else {
            attrs.push((key, ""));
            rest = tail;
            continue;
        };
        let (value, tail) = match value.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
            None => value.split_once(char::is_whitespace).unwrap_or((value, "")),
        };
        attrs.push((key, value));
        rest = tail;
    }
    (lang, attrs)
}

/// Returns `None` if `url` is not a link to a Markdown file, and `Some(None)`
/// if it is a link to a file that doesn't exist.
fn resolve_md_link(url: &str, resolve_link: LinkResolver) -> Option<Option<String>> {
    if url.contains("://") || url.starts_with('/') || url.starts_with('#') {
        return None;
    }
    let (path, fragment) = match url.split_once('#') {
        Some((p, f)) => (p, Some(f)),
        None => (url, None),
    };
    if !path.ends_with(".md") {
        return None;
    }
    Some(resolve_link(path).map(|resolved| match fragment {
        Some(f) => format!("{resolved}#{f}"),
        None => resolved,
    }))
}

// Render text and inline code with a `<wbr>` after each `/` followed by a
// letter, so long paths like `src/foo/bar.rs` can break across lines. The
// `<wbr>` is added only when rendering, so heading ids and excerpts don't
// include it.
create_formatter!(Formatter, {
    NodeValue::Text(ref literal) => |context, entering| {
        if entering {
            write_breakable(context, literal)?;
        }
    },
    NodeValue::Code(ref code) => |context, entering| {
        if entering {
            context.write_str("<code>")?;
            write_breakable(context, &code.literal)?;
            context.write_str("</code>")?;
        }
    },
});

/// Write `text` HTML-escaped, with a `<wbr>` between each `/` and a following
/// alphabetic character.
fn write_breakable(output: &mut dyn fmt::Write, text: &str) -> fmt::Result {
    output.write_str(&breakable(text))
}

fn breakable(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut start = 0;
    for (i, _) in text.match_indices('/') {
        let after = i + 1;
        if text[after..].starts_with(char::is_alphabetic) {
            out.push_str(&escape_html(&text[start..after]));
            out.push_str("<wbr>");
            start = after;
        }
    }
    out.push_str(&escape_html(&text[start..]));
    out
}

struct Highlighter;

impl SyntaxHighlighterAdapter for Highlighter {
    fn write_highlighted(
        &self,
        output: &mut dyn fmt::Write,
        lang: Option<&str>,
        code: &str,
    ) -> fmt::Result {
        output.write_str(&highlight(lang.unwrap_or(""), code))
    }

    fn write_pre_tag(
        &self,
        output: &mut dyn fmt::Write,
        attributes: HashMap<&'static str, Cow<'_, str>>,
    ) -> fmt::Result {
        write_tag(output, "pre", attributes)
    }

    fn write_code_tag(
        &self,
        output: &mut dyn fmt::Write,
        attributes: HashMap<&'static str, Cow<'_, str>>,
    ) -> fmt::Result {
        write_tag(output, "code", attributes)
    }
}

fn write_tag(
    output: &mut dyn fmt::Write,
    tag: &str,
    attributes: HashMap<&'static str, Cow<'_, str>>,
) -> fmt::Result {
    write!(output, "<{tag}")?;
    let mut attributes: Vec<_> = attributes.into_iter().collect();
    attributes.sort();
    for (name, value) in attributes {
        write!(output, " {name}=\"{}\"", escape_html(&value))?;
    }
    output.write_str(">")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breaks_paths() {
        assert_eq!(breakable("src/main.rs"), "src/<wbr>main.rs");
        assert_eq!(breakable("/usr/lib"), "/<wbr>usr/<wbr>lib");
        assert_eq!(breakable("1/2 and a//b"), "1/2 and a//<wbr>b");
        assert_eq!(breakable("a/ b</c>"), "a/ b&lt;/<wbr>c&gt;");
    }

    #[test]
    fn renders_wbr() {
        let html = |md| {
            render(md, &|_| None, &CodeSources::default(), Footnotes::Bottom)
                .unwrap()
                .html
        };
        assert_eq!(
            html("# In `src/main.rs`\n\nSee src/lib.rs.\n\n```\nsrc/main.rs\n```\n"),
            "<h1 id=\"in-srcmainrs\">In <code>src/<wbr>main.rs</code>\
             <a href=\"#in-srcmainrs\" aria-label=\"Link to heading 'In src/main.rs'\" \
             data-heading-content=\"In src/main.rs\" class=\"anchor\"></a></h1>\n\
             <p>See src/<wbr>lib.rs.</p>\n<pre><code>src/main.rs\n</code></pre>\n"
        );
    }
}
