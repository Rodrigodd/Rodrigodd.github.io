//! Warnings about the site's sources, collected during the build and printed
//! by the caller, in the format chosen with `--message-format`.

use std::io::IsTerminal;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use annotate_snippets::{AnnotationKind, Level, Renderer, Snippet};

/// How diagnostics are printed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum MessageFormat {
    /// Rendered with the source snippet.
    Human,
    /// One line per warning: `path:line:column: warning: message`.
    Short,
    /// One JSON object per line.
    Json,
}

/// A warning pointing at a source file.
pub struct Diagnostic {
    pub title: String,
    pub path: PathBuf,
    /// The whole file that `annotations` point into.
    pub source: Arc<str>,
    /// Byte ranges in `source` and their labels; the first one is the primary.
    pub annotations: Vec<(Range<usize>, String)>,
}

impl Diagnostic {
    /// Print the diagnostic to stderr.
    pub fn emit(&self, format: MessageFormat) {
        let color = std::io::stderr().is_terminal();
        match format {
            MessageFormat::Human => {
                let renderer = if color {
                    Renderer::styled()
                } else {
                    Renderer::plain()
                };
                eprintln!("{}\n", self.render(&renderer));
            }
            MessageFormat::Short => eprintln!("{}", self.short(color)),
            MessageFormat::Json => eprintln!("{}", self.json()),
        }
    }

    fn render(&self, renderer: &Renderer) -> String {
        let mut snippet = Snippet::source(&*self.source).path(self.path.to_string_lossy());
        for (i, (span, label)) in self.annotations.iter().enumerate() {
            let kind = if i == 0 {
                AnnotationKind::Primary
            } else {
                AnnotationKind::Context
            };
            snippet = snippet.annotation(kind.span(span.clone()).label(label));
        }
        let report = &[Level::WARNING.primary_title(&self.title).element(snippet)];
        renderer.render(report).to_string()
    }

    fn short(&self, color: bool) -> String {
        let path = self.path.to_string_lossy();
        let title = &self.title;
        let (line, column) = self
            .annotations
            .first()
            .map_or((1, 1), |(span, _)| self.line_column(span.start));
        if color {
            // Like rustc: `warning` in bold yellow, the message in bold.
            format!("{path}:{line}:{column}: \x1b[1;33mwarning\x1b[0m\x1b[1m: {title}\x1b[0m")
        } else {
            format!("{path}:{line}:{column}: warning: {title}")
        }
    }

    fn json(&self) -> serde_json::Value {
        let path = self.path.to_string_lossy();
        let spans: Vec<_> = self
            .annotations
            .iter()
            .enumerate()
            .map(|(i, (span, label))| {
                let (line_start, column_start) = self.line_column(span.start);
                let (line_end, column_end) = self.line_column(span.end);
                serde_json::json!({
                    "file_name": path,
                    "byte_start": span.start,
                    "byte_end": span.end,
                    "line_start": line_start,
                    "line_end": line_end,
                    "column_start": column_start,
                    "column_end": column_end,
                    "is_primary": i == 0,
                    "label": (!label.is_empty()).then_some(label),
                })
            })
            .collect();
        serde_json::json!({
            "level": "warning",
            "message": self.title,
            "spans": spans,
            "rendered": self.render(&Renderer::plain()),
        })
    }

    /// The 1-based line and column (in characters) of the byte `offset`.
    fn line_column(&self, offset: usize) -> (usize, usize) {
        let before = &self.source[..offset];
        let line = before.matches('\n').count() + 1;
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        (line, before[line_start..].chars().count() + 1)
    }
}
