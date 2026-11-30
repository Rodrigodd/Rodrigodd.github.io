//! Links from code blocks to the reference code of a post.
//!
//! A post can point to a git repository in its front matter (`source:
//! code/embedded-rust-from-scratch`, usually a submodule), optionally at the
//! revision that the post refers to (`source: code/...@main`, a branch, tag or
//! commit; the checked out `HEAD` by default). Its code blocks can name the
//! file they come from, at an optional commit:
//!
//! ````markdown
//! ```rust source="src/main.rs@Blinking an LED"
//! ```
//! ````
//!
//! The commit is named by its subject (the first line of its message), and is
//! looked up in the history of the post's revision, so the post keeps working
//! when that history is rewritten. Anything else git understands (a hash, a
//! tag) also works. Code blocks without a commit use the post's revision.
//!
//! The code block gets a header with the file path, linking to the file on
//! GitHub, at the lines that the snippet was found at (see [`find_lines`]), or
//! at the lines given by `lines="10-25"`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};

use crate::diagnostic::Diagnostic;

/// A git repository with reference code, hosted on GitHub.
pub struct Repo {
    dir: PathBuf,
    /// e.g. `https://github.com/Rodrigodd/embedded-rust-from-scratch`
    url: String,
    /// The commit of the post's revision, used by code blocks that don't name
    /// one.
    head: String,
    /// The commits in the history of `head`, by subject.
    subjects: HashMap<String, Vec<String>>,
    commits: RefCell<HashMap<String, Result<String, String>>>,
    files: RefCell<HashMap<(String, String), Option<String>>>,
}

impl Repo {
    /// Open the repository at `dir`, with the code at revision `rev` (or
    /// `HEAD`).
    pub fn open(dir: &Path, rev: Option<&str>) -> Result<Repo> {
        let open = || -> Result<Repo> {
            let remote = git(dir, &["remote", "get-url", "origin"])?;
            let url = github_url(remote.trim())
                .ok_or_else(|| anyhow!("remote {:?} is not on GitHub", remote.trim()))?;
            let rev = rev.unwrap_or("HEAD");
            let head = rev_parse(dir, rev).ok_or_else(|| {
                anyhow!("unknown revision `{rev}` (in the `source` of the front matter)")
            })?;
            let mut subjects: HashMap<String, Vec<String>> = HashMap::new();
            for line in git(dir, &["log", "--format=%H%x00%s", &head])?.lines() {
                if let Some((hash, subject)) = line.split_once('\0') {
                    subjects
                        .entry(subject.to_string())
                        .or_default()
                        .push(hash.to_string());
                }
            }
            Ok(Repo {
                dir: dir.to_path_buf(),
                url,
                head,
                subjects,
                commits: RefCell::default(),
                files: RefCell::default(),
            })
        };
        open().with_context(|| {
            format!(
                "opening the source repository {} (is the submodule checked out? \
                 try `git submodule update --init`)",
                dir.display()
            )
        })
    }

    /// The directory of the repository.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The full hash of the commit that `rev` names: the subject of a commit
    /// in the history of the post's revision, or anything `git rev-parse`
    /// understands. On failure, returns why.
    pub fn commit(&self, rev: Option<&str>) -> Result<String, String> {
        let Some(rev) = rev else {
            return Ok(self.head.clone());
        };
        self.commits
            .borrow_mut()
            .entry(rev.to_string())
            .or_insert_with(|| match self.subjects.get(rev).map(Vec::as_slice) {
                Some([hash]) => Ok(hash.clone()),
                Some(hashes) => Err(format!(
                    "{} commits in the history of {} have this subject",
                    hashes.len(),
                    &self.head[..10]
                )),
                None => rev_parse(&self.dir, rev).ok_or_else(|| {
                    format!(
                        "no commit with this subject in the history of {}, \
                         and not a revision of {}",
                        &self.head[..10],
                        self.dir.display()
                    )
                }),
            })
            .clone()
    }

    /// The contents of `path` at `commit`.
    fn file(&self, commit: &str, path: &str) -> Option<String> {
        self.files
            .borrow_mut()
            .entry((commit.to_string(), path.to_string()))
            .or_insert_with(|| git(&self.dir, &["show", &format!("{commit}:{path}")]).ok())
            .clone()
    }
}

/// The full hash of the commit that `rev` names, if any.
fn rev_parse(dir: &Path, rev: &str) -> Option<String> {
    let spec = format!("{rev}^{{commit}}");
    git(dir, &["rev-parse", "--verify", "--quiet", &spec])
        .ok()
        .map(|s| s.trim().to_string())
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .context("running git")?;
    if !output.status.success() {
        bail!(
            "`git {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8(output.stdout)?)
}

/// The web URL of a GitHub remote, e.g. `git@github.com:owner/repo.git` or
/// `https://github.com/owner/repo.git` to `https://github.com/owner/repo`.
fn github_url(remote: &str) -> Option<String> {
    let path = remote
        .strip_prefix("git@github.com:")
        .or_else(|| remote.strip_prefix("ssh://git@github.com/"))
        .or_else(|| remote.strip_prefix("https://github.com/"))?;
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    Some(format!("https://github.com/{path}"))
}

/// The file that the Markdown being rendered comes from, used to point
/// warnings at it.
pub struct Origin<'a> {
    pub path: &'a Path,
    /// The whole file, front matter included.
    pub text: &'a Arc<str>,
    /// The byte offset of the Markdown body in `text`.
    pub body_offset: usize,
}

impl Origin<'_> {
    /// The byte range of the 1-based `line` of the body.
    pub fn line_range(&self, line: usize) -> Range<usize> {
        let body = &self.text[self.body_offset..];
        let mut start = 0;
        for _ in 1..line {
            match body[start..].find('\n') {
                Some(i) => start += i + 1,
                None => break,
            }
        }
        let end = body[start..].find('\n').map_or(body.len(), |i| start + i);
        self.body_offset + start..self.body_offset + end
    }

    /// The byte range of `needle` in the 1-based `line` of the body, or of the
    /// whole line if it isn't there.
    pub fn span(&self, line: usize, needle: &str) -> Range<usize> {
        let range = self.line_range(line);
        match self.text[range.clone()].find(needle) {
            Some(i) if !needle.is_empty() => range.start + i..range.start + i + needle.len(),
            _ => range,
        }
    }

    pub fn warn(&self, title: &str, annotations: Vec<(Range<usize>, String)>) -> Diagnostic {
        Diagnostic {
            title: title.to_string(),
            path: self.path.to_path_buf(),
            source: self.text.clone(),
            annotations,
        }
    }
}

/// A code block with a `source` attribute.
pub struct Block<'a> {
    /// The value of `source`, e.g. `src/main.rs@Blinking an LED`.
    pub source: &'a str,
    /// The value of `lines`, e.g. `10-25`.
    pub lines: Option<&'a str>,
    pub code: &'a str,
    /// The 1-based line of the opening fence in the Markdown body.
    pub fence_line: usize,
}

/// What the header of a code block shows.
pub struct Header {
    pub path: String,
    pub url: Option<String>,
}

/// Resolve the header of a code block, adding a warning to `diagnostics` if
/// the file, or the snippet in it, can't be found.
pub fn resolve(
    block: &Block,
    repo: Option<&Repo>,
    origin: Option<&Origin>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Header {
    // The path comes first, as a commit subject is more likely to have an `@`.
    let (path, rev) = match block.source.split_once('@') {
        Some((path, rev)) => (path, Some(rev)),
        None => (block.source, None),
    };
    let header = |url| Header {
        path: path.to_string(),
        url,
    };
    let mut warn = |title: &str, annotations: Vec<(Range<usize>, String)>| {
        if let Some(origin) = origin {
            diagnostics.push(origin.warn(title, annotations));
        }
    };
    let source_span = || {
        origin.map_or(0..0, |o| {
            o.span(block.fence_line, &format!("source=\"{}\"", block.source))
        })
    };

    let Some(repo) = repo else {
        warn(
            "code block has a `source`, but the front matter has no `source` repository",
            vec![(source_span(), String::new())],
        );
        return header(None);
    };
    let commit = match repo.commit(rev) {
        Ok(commit) => commit,
        Err(why) => {
            warn(
                &format!("unknown revision `{}`", rev.unwrap_or_default()),
                vec![(source_span(), why)],
            );
            return header(None);
        }
    };
    let blob = format!("{}/blob/{commit}/{path}", repo.url);

    if let Some(lines) = block.lines {
        let fragment = match lines.split_once('-') {
            Some((a, b)) => format!("#L{}-L{}", a.trim(), b.trim()),
            None => format!("#L{}", lines.trim()),
        };
        return header(Some(blob + &fragment));
    }

    let Some(file) = repo.file(&commit, path) else {
        warn(
            &format!("`{path}` not found"),
            vec![(
                source_span(),
                format!("no such file at commit {}", &commit[..10]),
            )],
        );
        return header(Some(blob));
    };
    match find_lines(block.code, &file) {
        Ok((first, last)) if first == last => header(Some(format!("{blob}#L{first}"))),
        Ok((first, last)) => header(Some(format!("{blob}#L{first}-L{last}"))),
        Err(unmatched) => {
            let mut annotations = Vec::new();
            if let Some(origin) = origin {
                // The code starts at the line after the fence.
                let line = origin.line_range(block.fence_line + 1 + unmatched);
                let code_line = &origin.text[line.clone()];
                let indent = code_line.len() - code_line.trim_start().len();
                annotations.push((
                    line.start + indent..line.end,
                    format!("this line was not found in `{path}`"),
                ));
            }
            annotations.push((source_span(), format!("at commit {}", &commit[..10])));
            warn("code block doesn't match its source", annotations);
            header(Some(blob))
        }
    }
}

/// A line of code that takes part in the matching.
struct Line<'a> {
    /// The 0-based line index.
    index: usize,
    indent: usize,
    text: &'a str,
}

/// The lines that take part in the matching: blank lines are ignored, and in
/// the snippet so are lines with `...`, which mark elided code.
fn lines(code: &str, is_snippet: bool) -> Vec<Line<'_>> {
    code.lines()
        .enumerate()
        .map(|(index, line)| Line {
            index,
            indent: indent_width(line),
            text: line.trim(),
        })
        .filter(|l| !l.text.is_empty() && !(is_snippet && l.text.contains("...")))
        .collect()
}

fn indent_width(line: &str) -> usize {
    line.chars()
        .take_while(|c| c.is_whitespace())
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum()
}

/// Find the lines of `file` that `snippet` was copied from, as a 1-based
/// inclusive range.
///
/// The (non ignored) lines of the snippet must appear in the file in the same
/// order, with the same indentation relative to the first one, but the file
/// can have other lines between them, so a snippet can join separate parts of
/// the file. Of all the matches, the shortest one is used.
///
/// On failure, returns the 0-based index (in `snippet`) of the first line that
/// couldn't be matched, in the attempt that went the furthest.
pub fn find_lines(snippet: &str, file: &str) -> Result<(usize, usize), usize> {
    let wanted = lines(snippet, true);
    let haystack = lines(file, false);
    let Some(first) = wanted.first() else {
        return Err(0);
    };

    let mut best: Option<(usize, usize)> = None;
    let mut furthest = 0;
    for start in 0..haystack.len() {
        if haystack[start].text != first.text {
            continue;
        }
        // Each line must have the same indentation, relative to the first one,
        // as in the snippet.
        let base = haystack[start].indent as isize - first.indent as isize;
        let mut matched = 1;
        let mut last = start;
        for line in &haystack[start + 1..] {
            let Some(want) = wanted.get(matched) else {
                break;
            };
            if line.text == want.text && line.indent as isize - want.indent as isize == base {
                matched += 1;
                last = line.index;
            }
        }
        furthest = furthest.max(matched);
        if matched == wanted.len() {
            let range = (haystack[start].index, last.max(haystack[start].index));
            if best.is_none_or(|(a, b)| range.1 - range.0 < b - a) {
                best = Some(range);
            }
        }
    }
    match best {
        Some((first, last)) => Ok((first + 1, last + 1)),
        None => Err(wanted[furthest.min(wanted.len() - 1)].index),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "\
fn a() {
    foo();
}

fn b() {
    bar();
    baz();
}
";

    #[test]
    fn contiguous() {
        assert_eq!(find_lines("fn b() {\n    bar();", FILE), Ok((5, 6)));
    }

    #[test]
    fn indentation_is_relative() {
        assert_eq!(find_lines("bar();\nbaz();", FILE), Ok((6, 7)));
        assert_eq!(find_lines("  bar();\nbaz();", FILE), Err(1));
    }

    #[test]
    fn gaps_and_elisions() {
        assert_eq!(
            find_lines("fn a() {\n    // ...\n\n}\nfn b() {", FILE),
            Ok((1, 5))
        );
        assert_eq!(find_lines("fn b() {\n    baz();\n}", FILE), Ok((5, 8)));
    }

    #[test]
    fn shortest_match() {
        assert_eq!(find_lines("}", FILE), Ok((3, 3)));
    }

    #[test]
    fn not_found() {
        assert_eq!(find_lines("fn b() {\n    qux();", FILE), Err(1));
        assert_eq!(find_lines("fn c() {}", FILE), Err(0));
    }

    #[test]
    fn github_urls() {
        let url = Some("https://github.com/a/b".to_string());
        assert_eq!(github_url("git@github.com:a/b.git"), url);
        assert_eq!(github_url("https://github.com/a/b"), url);
        assert_eq!(github_url("https://gitlab.com/a/b"), None);
    }
}
