//! Footnotes rendered where they are written, instead of at the end of the
//! post (see [`Footnotes`]).
//!
//! Comrak is told to leave the footnote definitions where they are in the
//! document, and here each one is turned into an aside (or a `<details>`) by
//! wrapping its children in raw HTML blocks. A definition belongs to the
//! block written right before it (its *anchor*): `inline` and `fold` notes stay
//! right after it, and sidenotes are moved right before it, inside a
//! `div.fn-group`, so they can float to the right margin aligned with its
//! top. On narrow screens the group is a flex column that puts the notes back
//! after the block (see `sass/main.scss`).

use std::collections::HashMap;
use std::sync::LazyLock;

use comrak::Arena;
use comrak::nodes::{Ast, AstNode, LineColumn, NodeHtmlBlock, NodeValue};
use regex::Regex;

use crate::code_source::Origin;
use crate::content::Footnotes;
use crate::diagnostic::Diagnostic;
use crate::highlight::escape_html;

pub fn place<'a>(
    arena: &'a Arena<'a>,
    root: &'a AstNode<'a>,
    mode: Footnotes,
    origin: Option<&Origin>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if mode == Footnotes::Bottom {
        return;
    }
    let mut warn = |title: String, annotations: Vec<(usize, String, String)>| {
        if let Some(origin) = origin {
            let annotations = annotations
                .into_iter()
                .map(|(line, needle, label)| (origin.span(line, &needle), label))
                .collect();
            diagnostics.push(origin.warn(&title, annotations));
        }
    };

    for (line, text) in undefined_references(root) {
        warn(
            format!("footnote `{text}` has no definition"),
            vec![(line, text, "referenced here".into())],
        );
    }

    // The references to each footnote, by name.
    let mut references: HashMap<String, Vec<&'a AstNode<'a>>> = HashMap::new();
    for node in root.descendants() {
        if let NodeValue::FootnoteReference(nfr) = &node.data().value {
            references.entry(nfr.name.clone()).or_default().push(node);
        }
    }

    let definitions: Vec<_> = root
        .descendants()
        .filter(|n| matches!(n.data().value, NodeValue::FootnoteDefinition(_)))
        .map(|def| (def, anchor(def)))
        .collect();

    // The anchors already wrapped in a `div.fn-group`.
    let mut groups: Vec<&'a AstNode<'a>> = Vec::new();

    for (def, anchor) in definitions {
        let (name, total_references, line) = {
            let data = def.data();
            let NodeValue::FootnoteDefinition(nfd) = &data.value else {
                unreachable!()
            };
            (
                nfd.name.clone(),
                nfd.total_references,
                data.sourcepos.start.line,
            )
        };
        let def_text = format!("[^{name}]:");
        let refs = references.get(&name).map(Vec::as_slice).unwrap_or_default();

        let Some(&first_ref) = refs.first().filter(|_| total_references > 0) else {
            warn(
                format!("footnote `[^{name}]` is never referenced"),
                vec![(line, def_text, "defined here, and not rendered".into())],
            );
            def.detach();
            continue;
        };
        let ref_annotation = |node: &AstNode, label: &str| {
            (
                node.data().sourcepos.start.line,
                format!("[^{name}]"),
                label.to_string(),
            )
        };

        if refs.len() > 1 {
            let mut annotations = vec![(line, def_text.clone(), "rendered only here".into())];
            annotations.extend(refs.iter().map(|r| ref_annotation(r, "referenced here")));
            warn(
                format!("footnote `[^{name}]` is referenced more than once"),
                annotations,
            );
        }

        let in_anchor =
            |r: &&'a AstNode<'a>| anchor.is_some_and(|a| r.ancestors().any(|n| n.same_node(a)));
        if !refs.iter().any(in_anchor) {
            let ref_line = first_ref.data().sourcepos.start.line;
            let title = if line < ref_line {
                format!("footnote `[^{name}]` is defined before its reference")
            } else {
                format!(
                    "footnote `[^{name}]` is not defined right after the block that references it"
                )
            };
            warn(
                title,
                vec![
                    (line, def_text, "rendered here".into()),
                    ref_annotation(first_ref, "referenced here"),
                ],
            );
        }

        let ix = match &first_ref.data().value {
            NodeValue::FootnoteReference(nfr) => nfr.ix,
            _ => unreachable!(),
        };
        let (open, close) = note_html(mode, &name, ix);

        // Where the note goes: before its anchor for sidenotes, otherwise
        // where it is.
        let target = match (mode, anchor) {
            (Footnotes::Sidenote { .. }, Some(anchor)) => {
                if !groups.iter().any(|g| g.same_node(anchor)) {
                    groups.push(anchor);
                    anchor.insert_before(html_block(arena, "<div class=\"fn-group\">\n"));
                    anchor.insert_after(html_block(arena, "</div>\n"));
                }
                anchor
            }
            _ => def,
        };
        target.insert_before(html_block(arena, &open));
        let children: Vec<_> = def.children().collect();
        for child in children {
            target.insert_before(child);
        }
        target.insert_before(html_block(arena, &close));
        def.detach();
    }
}

/// The block that a footnote definition is written after, skipping other
/// definitions, so consecutive definitions share it.
fn anchor<'a>(def: &'a AstNode<'a>) -> Option<&'a AstNode<'a>> {
    def.preceding_siblings()
        .skip(1)
        .find(|n| !matches!(n.data().value, NodeValue::FootnoteDefinition(_)))
}

/// The opening and closing HTML of a note.
fn note_html(mode: Footnotes, name: &str, ix: u32) -> (String, String) {
    let (fold, sidenote) = match mode {
        Footnotes::Bottom | Footnotes::Inline => (false, false),
        Footnotes::Fold => (true, false),
        Footnotes::Sidenote { fold } => (fold, true),
    };
    let class = if sidenote {
        "footnote sidenote"
    } else {
        "footnote"
    };
    let id = escape_html(&format!("fn-{name}"));
    let body = format!(
        "<div class=\"footnote-body\" id=\"{id}\"><sup class=\"footnote-num\">{ix}</sup>\n"
    );
    if fold {
        (
            format!(
                "<details class=\"{class}\"><summary><span>Footnote {ix}</span></summary>{body}"
            ),
            "</div></details>\n".into(),
        )
    } else {
        (
            format!("<aside class=\"{class}\" id=\"{id}\">{body}"),
            "</div></aside>\n".into(),
        )
    }
}

fn html_block<'a>(arena: &'a Arena<'a>, html: &str) -> &'a AstNode<'a> {
    arena.alloc(
        Ast::new(
            NodeValue::HtmlBlock(NodeHtmlBlock {
                block_type: 6,
                literal: html.to_string(),
            }),
            LineColumn { line: 0, column: 0 },
        )
        .into(),
    )
}

/// The references without a definition, which comrak leaves as text, e.g.
/// `[^linker]`, with their line.
fn undefined_references<'a>(root: &'a AstNode<'a>) -> Vec<(usize, String)> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\^[^\]\s]+\]").unwrap());
    let mut found = Vec::new();
    for node in root.descendants() {
        // The text may be split in several consecutive text nodes.
        let mut run = String::new();
        let mut line = 0;
        let children: Vec<_> = node.children().collect();
        for (i, child) in children.iter().enumerate() {
            let data = child.data();
            if let NodeValue::Text(text) = &data.value {
                if run.is_empty() {
                    line = data.sourcepos.start.line;
                }
                run.push_str(text);
            }
            let is_text = matches!(data.value, NodeValue::Text(_));
            if !is_text || i + 1 == children.len() {
                found.extend(RE.find_iter(&run).map(|m| (line, m.as_str().to_string())));
                run.clear();
            }
        }
    }
    found
}
