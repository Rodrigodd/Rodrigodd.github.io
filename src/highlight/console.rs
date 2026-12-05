//! Highlighter for `console` code blocks: terminal sessions, with commands
//! after a prompt (`$ ` or `> `), each followed by its output.
//!
//! Commands are tokenized here. The output of a command is highlighted by a
//! highlighter for the program that printed it, chosen from the command line,
//! with a file per program. The output of other programs is plain text.
//!
//! The highlighters are a best effort: a line they don't recognize is left
//! plain. Programs that color their output in a terminal (like cargo) are
//! highlighted with the same colors, using the `term-*` classes (see
//! `sass/main.scss`). Programs that don't (like objdump) are highlighted with
//! the tags of the highlight theme.

mod cargo;
mod objdump;
mod probe_rs;
mod readelf;
mod rustc;

use super::tokens::Tokens;

const PROMPTS: &[&str] = &["$ ", "> "];

/// Terminal colors (see `sass/main.scss`).
const PROMPT: &str = "term-prompt";
const BOLD: &str = "term-bold";
/// Headers and table column names, in bright white (or black, in the light theme).
const HEADER: &str = "term-bold term-bright";
const BRIGHT: &str = "term-bright";
const RED: &str = "term-bold term-red";
const GREEN: &str = "term-bold term-green";
const YELLOW: &str = "term-bold term-yellow";
const BLUE: &str = "term-bold term-blue";
const CYAN: &str = "term-bold term-cyan";

/// A highlighter for the output of a program, fed a line at a time, without
/// its line terminator.
trait Output {
    fn line(&mut self, line: &str, tokens: &mut Tokens);
}

/// The output of a program without a highlighter.
struct Plain;

impl Output for Plain {
    fn line(&mut self, line: &str, tokens: &mut Tokens) {
        tokens.plain(line);
    }
}

pub fn highlight(code: &str) -> Tokens {
    let mut tokens = Tokens::default();
    // The highlighter of the output of the last command, or `None` before the
    // first command.
    let mut output: Option<Box<dyn Output>> = None;
    let mut lines = code.split_inclusive('\n');
    while let Some(line) = lines.next() {
        let (text, eol) = split_eol(line);
        if let Some(prompt) = PROMPTS.iter().find(|p| text.starts_with(**p)) {
            tokens.class(PROMPT, prompt);
            let (mut text, mut eol) = (&text[prompt.len()..], eol);
            let mut command = String::new();
            // Whether the next word is a program name.
            let mut program = true;
            loop {
                command_line(text, &mut program, &mut tokens);
                tokens.plain(eol);
                // A command continues in the next line if it ends with `\`.
                let Some(start) = text.strip_suffix('\\') else {
                    command.push_str(text);
                    break;
                };
                command.push_str(start);
                let Some(next) = lines.next() else { break };
                (text, eol) = split_eol(next);
            }
            output = Some(for_command(&words(&command)));
            continue;
        }
        let trimmed = text.trim();
        if trimmed == "..." || trimmed == "[...]" {
            // Output elided by the author.
            tokens.tag("c", text);
        } else if let Some(output) = &mut output {
            output.line(text, &mut tokens);
        } else if trimmed.starts_with('#') {
            // A comment before the first command.
            tokens.tag("c", text);
        } else {
            tokens.plain(text);
        }
        tokens.plain(eol);
    }
    tokens
}

/// Split the line terminator off `line`.
fn split_eol(line: &str) -> (&str, &str) {
    match line.strip_suffix('\n') {
        Some(text) => match text.strip_suffix('\r') {
            Some(text) => (text, "\r\n"),
            None => (text, "\n"),
        },
        None => (line, ""),
    }
}

/// The highlighter for the output of `command`, given as its words.
fn for_command(words: &[String]) -> Box<dyn Output> {
    let Some(program) = words.first() else {
        return Box::new(Plain);
    };
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let name = name.strip_suffix(".exe").unwrap_or(name);
    match name {
        "cargo" => {
            let subcommand = words[1..].iter().find(|w| !w.starts_with(['-', '+']));
            let inner: Option<Box<dyn Output>> = match subcommand.map(String::as_str) {
                // From cargo-binutils, which runs llvm-objdump.
                Some("objdump") => Some(Box::new(objdump::Objdump)),
                // From probe-rs.
                Some("flash" | "embed") => Some(Box::new(probe_rs::ProbeRs)),
                _ => None,
            };
            Box::new(cargo::Cargo::new(inner))
        }
        "rustc" => Box::new(rustc::Rustc),
        "probe-rs" => Box::new(probe_rs::ProbeRs),
        // Also `llvm-objdump`, and binutils for other targets, like
        // `aarch64-linux-gnu-objdump`.
        _ if name == "objdump" || name.ends_with("-objdump") => Box::new(objdump::Objdump),
        _ if name == "readelf" || name.ends_with("-readelf") => {
            Box::new(readelf::Readelf::default())
        }
        _ => Box::new(Plain),
    }
}

/// Characters that are shell operators, which end a word.
fn is_operator(c: char) -> bool {
    matches!(c, '|' | '&' | ';' | '<' | '>' | '(' | ')')
}

/// The words of the first command in `command`, without quotes, up to the
/// first operator (like `|`).
fn words(command: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    for c in command.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => word.get_or_insert_default().push(c),
            None if c == '\'' || c == '"' => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            None if c.is_whitespace() => words.extend(word.take()),
            None if is_operator(c) || (c == '#' && word.is_none()) => break,
            None => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    words
}

/// Highlight a line of a command (after the prompt): the program name, its
/// options, strings, variables, operators and comments. `program` tells
/// whether the next word is a program name.
fn command_line(line: &str, program: &mut bool, tokens: &mut Tokens) {
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        let len = if c.is_whitespace() {
            let len = rest
                .find(|c: char| !c.is_whitespace())
                .unwrap_or(rest.len());
            tokens.plain(&rest[..len]);
            len
        } else if c == '#' {
            tokens.tag("c", rest);
            rest.len()
        } else if c == '\'' || c == '"' {
            let len = rest[1..].find(c).map_or(rest.len(), |i| i + 2);
            tokens.tag("s", &rest[..len]);
            *program = false;
            len
        } else if c == '\\' && rest.len() == 1 {
            // Line continuation.
            tokens.tag("o", rest);
            1
        } else if is_operator(c) {
            let len = rest.find(|c: char| !is_operator(c)).unwrap_or(rest.len());
            let op = &rest[..len];
            tokens.tag("o", op);
            // The command after a pipe, `&&`, `;`, etc. Not after a
            // redirection, which is followed by a file name.
            *program = !op.contains(['<', '>']);
            len
        } else {
            let len = rest
                .find(|c: char| c.is_whitespace() || is_operator(c) || c == '\'' || c == '"')
                .unwrap_or(rest.len());
            let word = &rest[..len];
            let tag = if *program && is_assignment(word) {
                // An environment variable for the command, like `FOO=1 cmd`.
                Some("v")
            } else if *program {
                *program = false;
                Some("f")
            } else if word.starts_with('-') {
                Some("at")
            } else if word.starts_with('$') {
                Some("v")
            } else {
                None
            };
            tokens.push(tag, word);
            len
        };
        rest = &rest[len..];
    }
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// A status line, like cargo's `   Compiling foo`: a capitalized word
/// right-aligned to `width` columns, followed by a space or the end of the
/// line. Returns the indented word and the rest of the line.
fn status(line: &str, width: usize) -> Option<(&str, &str)> {
    let (head, rest) = line.split_at_checked(width)?;
    let word = head.trim_start_matches(' ');
    let mut chars = word.chars();
    let capitalized = chars.next().is_some_and(|c| c.is_ascii_uppercase())
        && chars.all(|c| c.is_ascii_lowercase());
    (capitalized && (rest.is_empty() || rest.starts_with(' '))).then_some((head, rest))
}

/// Whether `word` is a number: decimal, hexadecimal with a `0x` prefix, or
/// hexadecimal digits with at least one decimal digit (like `7f` or
/// `000000000000000d`, but not `add`).
fn is_number(word: &str) -> bool {
    if let Some(hex) = word.strip_prefix("0x") {
        return !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit());
    }
    !word.is_empty()
        && word.bytes().all(|b| b.is_ascii_hexdigit())
        && word.bytes().any(|b| b.is_ascii_digit())
}

#[cfg(test)]
fn test_highlight(code: &str) -> String {
    crate::highlight::highlight("console", code)
}

#[cfg(test)]
mod tests {
    use super::test_highlight as highlight;

    #[test]
    fn highlights_commands() {
        let html = highlight("$ readelf -h hello.o | grep 'Class' > out.txt # a comment\n");
        assert!(
            html.starts_with("<span class=\"term-prompt\">$ </span>"),
            "{html}"
        );
        assert!(
            html.contains("<a-f>readelf</a-f> <a-at>-h</a-at> hello.o"),
            "{html}"
        );
        assert!(
            html.contains("<a-o>|</a-o> <a-f>grep</a-f> <a-s>'Class'</a-s>"),
            "{html}"
        );
        assert!(
            html.contains("<a-o>&gt;</a-o> out.txt"),
            "redirection target is a file: {html}"
        );
        assert!(html.contains("<a-c># a comment</a-c>"), "{html}");
    }

    #[test]
    fn continues_commands() {
        let html = highlight("$ readelf \\\n  -h hello.o\nELF Header:\n  Class:  ELF64\n");
        assert!(
            html.contains("<a-o>\\</a-o>\n  <a-at>-h</a-at> hello.o\n"),
            "{html}"
        );
        // The output is still highlighted as readelf's.
        assert!(
            html.contains("ELF Header:</span>\n  Class:  ELF64"),
            "{html}"
        );
    }

    #[test]
    fn windows_prompt() {
        let html = highlight("> factor.exe\n123456\n");
        assert!(
            html.contains("<span class=\"term-prompt\">&gt; </span><a-f>factor.exe</a-f>"),
            "{html}"
        );
        assert!(
            html.ends_with("\n123456\n"),
            "output of other programs is plain: {html}"
        );
    }

    #[test]
    fn comments_and_elisions() {
        let html = highlight("# for `>>>+`\n$ ./hello\nHello World!\n...\n");
        assert!(
            html.starts_with("<a-c># for `&gt;&gt;&gt;+`</a-c>"),
            "{html}"
        );
        assert!(html.contains("\nHello World!\n<a-c>...</a-c>\n"), "{html}");
    }

    #[test]
    fn words() {
        assert_eq!(
            super::words("cargo objdump -- \"--disassemble=_start\" | less"),
            ["cargo", "objdump", "--", "--disassemble=_start"]
        );
    }
}
