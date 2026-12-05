//! Running the commands of `console` code blocks, to update their output
//! (`cargo run -- console <post>...`).
//!
//! A `console` block runs if it has a `source` attribute naming a directory
//! of the post's `source` repository, at an optional commit (named like in
//! `code_source.rs`, by its subject):
//!
//! ````markdown
//! ```console source=".@Configuring the Linker"
//! # $ cargo build
//! $ readelf -h target/thumbv6m-none-eabi/debug/embedded-rust-from-scratch
//! ELF Header:
//! ...
//! ```
//! ````
//!
//! Lines starting with `$ ` are commands, and the lines after them are their
//! output. Lines starting with `# $ ` are hidden commands: they run, but are
//! not rendered, and their output is not kept. Lines before the first command
//! are kept as they are.
//!
//! The commit is checked out in a temporary git worktree, and all the commands
//! of a block run in a single `sh`, in the named directory, so state like `cd`
//! carries over between them. Standard error is merged into standard output,
//! as on a terminal. The output of each visible command replaces the lines
//! after it, with trailing whitespace removed from each line (it is invisible
//! when rendered). A command that fails is reported, but its output is still
//! kept.
//!
//! The path of the temporary worktree is replaced in the output by
//! `<console_projects_dir>/<repository name>` (from `site.toml`), so outputs
//! don't change with each run.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use comrak::nodes::NodeValue;
use comrak::{Arena, parse_document};

use crate::code_source::Repo;
use crate::content;
use crate::markdown::parse_info;

const PROMPT: &str = "$ ";
const HIDDEN_PROMPT: &str = "# $ ";

/// Remove the hidden commands of the code of a `console` block.
pub fn strip_hidden(code: &str) -> String {
    code.split_inclusive('\n')
        .filter(|line| !line.starts_with(HIDDEN_PROMPT))
        .collect()
}

pub struct RunOptions {
    /// Only print a diff of the changes, instead of writing them.
    pub check: bool,
    /// Only run the block whose opening fence is at this (1-based) line.
    pub line: Option<usize>,
    /// See `console_projects_dir` in `config.rs`.
    pub projects_dir: Option<String>,
}

/// Run the `console` blocks of the post at `path`, updating their output in
/// the file (or, with `check`, printing a diff of the changes). Returns the number of blocks whose output
/// changed (or would change).
pub fn run_post(path: &Path, root: &Path, opts: &RunOptions) -> Result<usize> {
    let post = content::load_post(path)?;
    let text = &*post.text;
    let body = &text[post.body_offset..];
    // The line of the file where the body starts, minus one.
    let body_line = text[..post.body_offset].matches('\n').count();

    let blocks = console_blocks(body)?;
    let blocks: Vec<_> = blocks
        .into_iter()
        .filter(|b| opts.line.is_none_or(|l| l == body_line + b.fence_line))
        .collect();
    if blocks.is_empty() {
        if let Some(line) = opts.line {
            bail!("no `console` block with a `source` at line {line}");
        }
        return Ok(0);
    }

    let repo_dir = post
        .source_repo
        .as_ref()
        .ok_or_else(|| anyhow!("the front matter has no `source` repository"))?;
    let repo = Repo::open(&root.join(repo_dir), post.code_rev.as_deref())?;

    let mut lines: Vec<String> = body.split_inclusive('\n').map(String::from).collect();
    let mut changed = 0;
    // From the last block, so the line numbers of the others stay valid.
    for block in blocks.iter().rev() {
        let line = body_line + block.fence_line;
        eprintln!("running {}:{line} ({})", path.display(), block.source);
        let new = run_block(&repo, block, opts.projects_dir.as_deref())
            .with_context(|| format!("running the block at {}:{line}", path.display()))?;
        // The lines between the fences.
        let range = block.fence_line..block.fence_line + block.code_lines;
        let old: String = lines[range.clone()].concat();
        if old != new {
            changed += 1;
            if opts.check {
                eprintln!("{}:{line}: the output of the block changed", path.display());
            }
            lines.splice(range, new.split_inclusive('\n').map(String::from));
        }
    }

    if changed > 0 {
        let new = format!("{}{}", &text[..post.body_offset], lines.concat());
        if opts.check {
            print_diff(path, text, &new);
        } else {
            std::fs::write(path, new).with_context(|| format!("writing {}", path.display()))?;
        }
    }
    Ok(changed)
}

/// Print a unified diff from `old` to `new`, the contents of the file at
/// `path`, in color if the standard output is a terminal.
fn print_diff(path: &Path, old: &str, new: &str) {
    let path = path.display().to_string();
    let diff = similar::TextDiff::from_lines(old, new)
        .unified_diff()
        .context_radius(3)
        .header(&path, &path)
        .to_string();
    let color = std::io::stdout().is_terminal();
    for line in diff.lines() {
        let style = match line.as_bytes().first() {
            _ if !color => None,
            _ if line.starts_with("---") || line.starts_with("+++") => Some("1"),
            Some(b'@') => Some("36"),
            Some(b'-') => Some("31"),
            Some(b'+') => Some("32"),
            _ => None,
        };
        match style {
            Some(style) => println!("\x1b[{style}m{line}\x1b[0m"),
            None => println!("{line}"),
        }
    }
}

/// A `console` code block with a `source`.
struct ConsoleBlock {
    /// The value of `source`, e.g. `.@Configuring the Linker`.
    source: String,
    /// The code, between the fences.
    code: String,
    /// The 1-based line of the opening fence, in the body.
    fence_line: usize,
    /// The number of lines between the fences.
    code_lines: usize,
}

fn console_blocks(body: &str) -> Result<Vec<ConsoleBlock>> {
    let arena = Arena::new();
    let root = parse_document(&arena, body, &comrak::Options::default());
    let mut blocks = Vec::new();
    for node in root.descendants() {
        let data = node.data();
        let NodeValue::CodeBlock(block) = &data.value else {
            continue;
        };
        let (lang, attrs) = parse_info(&block.info);
        let Some((_, source)) = attrs.iter().find(|(k, _)| *k == "source") else {
            continue;
        };
        if lang != "console" {
            continue;
        }
        let fence_line = data.sourcepos.start.line;
        if !block.fenced || block.fence_offset != 0 || data.sourcepos.start.column != 1 {
            bail!(
                "line {fence_line}: a `console` block with a `source` must be an unindented fenced block"
            );
        }
        blocks.push(ConsoleBlock {
            source: source.to_string(),
            code: block.literal.clone(),
            fence_line,
            code_lines: block.literal.split_inclusive('\n').count(),
        });
    }
    Ok(blocks)
}

/// A line of a `console` block.
enum Line<'a> {
    /// A command (the whole line, and the command after the prompt).
    Command {
        line: &'a str,
        cmd: &'a str,
        hidden: bool,
    },
    /// Output, or text before the first command.
    Other(&'a str),
}

fn parse_lines(code: &str) -> Vec<Line<'_>> {
    code.lines()
        .map(|line| {
            if let Some(cmd) = line.strip_prefix(HIDDEN_PROMPT) {
                Line::Command {
                    line,
                    cmd,
                    hidden: true,
                }
            } else if let Some(cmd) = line.strip_prefix(PROMPT) {
                Line::Command {
                    line,
                    cmd,
                    hidden: false,
                }
            } else {
                Line::Other(line)
            }
        })
        .collect()
}

/// Run the commands of `block`, returning its new code.
fn run_block(repo: &Repo, block: &ConsoleBlock, projects_dir: Option<&str>) -> Result<String> {
    let (dir, rev) = match block.source.split_once('@') {
        Some((dir, rev)) => (dir, Some(rev)),
        None => (block.source.as_str(), None),
    };
    let commit = repo
        .commit(rev)
        .map_err(|why| anyhow!("unknown revision `{}`: {why}", rev.unwrap_or_default()))?;

    let lines = parse_lines(&block.code);
    let commands: Vec<&str> = lines
        .iter()
        .filter_map(|l| match l {
            Line::Command { cmd, .. } => Some(*cmd),
            Line::Other(_) => None,
        })
        .collect();
    if commands.is_empty() {
        bail!("the block has no commands (lines starting with `{PROMPT}`)");
    }

    let worktree = Worktree::add(repo.dir(), &commit)?;
    let outputs = run_commands(&worktree.path.join(dir), &commands)?;

    // Replace the worktree's path, also as the canonical path, in case the
    // temporary directory is behind a symbolic link.
    let mut paths = vec![worktree.path.to_string_lossy().into_owned()];
    if let Ok(canonical) = worktree.path.canonicalize() {
        paths.push(canonical.to_string_lossy().into_owned());
    }
    let repo_name = repo
        .dir()
        .canonicalize()?
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let replace = |s: &str| -> String {
        let Some(projects_dir) = projects_dir else {
            return s.to_string();
        };
        let to = format!("{}/{repo_name}", projects_dir.trim_end_matches('/'));
        paths
            .iter()
            .fold(s.to_string(), |s, from| s.replace(from, &to))
    };

    let mut code = String::new();
    let mut outputs = outputs.into_iter();
    let mut in_output = false;
    for line in &lines {
        match line {
            Line::Command { line, cmd, hidden } => {
                let (output, status) = outputs.next().unwrap();
                if status != 0 {
                    eprintln!("warning: `{cmd}` exited with status {status}");
                    if *hidden {
                        eprintln!("{}", replace(&output));
                    }
                }
                code.push_str(line);
                code.push('\n');
                if !hidden {
                    for out in replace(&output).lines() {
                        code.push_str(out.trim_end());
                        code.push('\n');
                    }
                }
                in_output = true;
            }
            // The old output is replaced, but lines before the first
            // command are kept.
            Line::Other(text) if !in_output => {
                code.push_str(text);
                code.push('\n');
            }
            Line::Other(_) => {}
        }
    }
    Ok(code)
}

/// Run `commands` in a single `sh`, in `dir`, returning the output and the
/// exit status of each.
fn run_commands(dir: &Path, commands: &[&str]) -> Result<Vec<(String, i32)>> {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let marker = format!("__console_block_{}_{nanos}__", std::process::id());
    let mut script = String::from("exec 2>&1\n");
    for cmd in commands {
        script.push_str(&format!("printf '%s\\n' '{marker}:start'\n"));
        script.push_str(cmd);
        // `$?` is expanded before `printf` runs. The newline before the marker
        // ends the output of commands that don't end it with one.
        script.push_str(&format!("\nprintf '\\n%s %s\\n' '{marker}:end' \"$?\"\n"));
    }

    let output = Command::new("sh")
        .arg("-c")
        .arg(&script)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .with_context(|| format!("running sh in {}", dir.display()))?;
    let stdout = String::from_utf8_lossy(&output.stdout);

    let start = format!("{marker}:start\n");
    let end = format!("\n{marker}:end ");
    let mut results = Vec::new();
    for (i, segment) in stdout.split(&start).skip(1).enumerate() {
        let Some((out, status)) = segment.rsplit_once(&end) else {
            bail!("`{}` did not finish (did it exit the shell?)", commands[i]);
        };
        let out = out.strip_suffix('\n').unwrap_or(out);
        let status = status.trim().parse().unwrap_or(-1);
        results.push((out.to_string(), status));
    }
    if results.len() != commands.len() {
        bail!(
            "`{}` did not run (did the shell exit before it?)",
            commands[results.len()]
        );
    }
    Ok(results)
}

/// A temporary git worktree, removed on drop.
struct Worktree {
    repo: PathBuf,
    /// `<temp dir>/<unique dir>/<repository name>`.
    path: PathBuf,
}

impl Worktree {
    fn add(repo: &Path, commit: &str) -> Result<Worktree> {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        // A fixed width, so the length of the path doesn't change between runs:
        // it ends up in the debug info of binaries, changing their size.
        let unique = format!("console-{:010}-{nanos:020}", std::process::id());
        let parent = std::env::temp_dir().join(unique);
        let name = repo
            .canonicalize()?
            .file_name()
            .unwrap_or_default()
            .to_owned();
        let path = parent.join(name);
        std::fs::create_dir_all(&parent)?;
        let status = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(["worktree", "add", "--quiet", "--detach"])
            .arg(&path)
            .arg(commit)
            .status()
            .context("running git")?;
        if !status.success() {
            let _ = std::fs::remove_dir_all(&parent);
            bail!("`git worktree add` failed");
        }
        Ok(Worktree {
            repo: repo.to_path_buf(),
            path,
        })
    }
}

impl Drop for Worktree {
    fn drop(&mut self) {
        let _ = Command::new("git")
            .arg("-C")
            .arg(&self.repo)
            .args(["worktree", "remove", "--force"])
            .arg(&self.path)
            .status();
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::remove_dir_all(parent);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_lines() {
        assert_eq!(
            strip_hidden("# $ cargo build\n$ ls\na\n# b\n"),
            "$ ls\na\n# b\n"
        );
    }

    #[test]
    fn runs_commands() {
        let dir = std::env::temp_dir();
        let out = run_commands(&dir, &["echo a; echo b >&2", "printf x", "true", "false"]).unwrap();
        assert_eq!(
            out,
            [
                ("a\nb".to_string(), 0),
                ("x".to_string(), 0),
                (String::new(), 0),
                (String::new(), 1),
            ]
        );
    }

    #[test]
    fn state_carries_over() {
        let dir = std::env::temp_dir();
        let out = run_commands(&dir, &["X=1", "echo $X"]).unwrap();
        assert_eq!(out[1].0, "1");
    }
}
