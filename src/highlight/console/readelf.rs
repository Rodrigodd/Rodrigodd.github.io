//! The output of readelf: a sequence of sections, each with a title (like
//! `Section Headers:`), which tells how to highlight the lines that follow:
//! as `key: value` pairs (the ELF header), as a table (section headers,
//! symbols, etc.), as a hex dump, or as the legend of the section flags.

use super::{BRIGHT, HEADER, Output, is_number};
use crate::highlight::tokens::Tokens;

#[derive(Default)]
pub struct Readelf {
    mode: Mode,
}

#[derive(Default, Clone, Copy)]
enum Mode {
    /// Lines between sections, like `Entry point 0x401000`.
    #[default]
    Prose,
    /// `key: value` pairs, like `  Class:   ELF64`.
    KeyValue,
    /// The header rows of a table, followed by its rows. In some tables, the
    /// fields from `name` on are a symbol name, like `_start` or `.data + 0`.
    TableHeader {
        name: Option<usize>,
    },
    Table {
        name: Option<usize>,
    },
    /// `  0x00000000 002e6461 7461002e 74657874 002e7368 ..data..text..sh`
    HexDump,
    /// `  W (write), A (alloc), X (execute), ...`
    Legend,
}

impl Output for Readelf {
    fn line(&mut self, line: &str, tokens: &mut Tokens) {
        if line.trim().is_empty() {
            tokens.plain(line);
            return;
        }
        if let Some(mode) = self.title(line, tokens) {
            self.mode = mode;
            return;
        }
        match self.mode {
            Mode::Prose => words(line, false, tokens),
            Mode::KeyValue => key_value(line, tokens),
            Mode::TableHeader { .. } if !line.contains(|c: char| c.is_ascii_digit()) => {
                let text = line.trim_start();
                tokens.plain(&line[..line.len() - text.len()]);
                tokens.class(BRIGHT, text);
            }
            Mode::TableHeader { name } | Mode::Table { name } => {
                self.mode = Mode::Table { name };
                row(line, name, tokens);
            }
            Mode::HexDump => hex_dump(line, tokens),
            Mode::Legend => legend(line, tokens),
        }
    }
}

impl Readelf {
    /// Highlight `line` if it is the title of a section, and return the mode
    /// of the lines that follow it.
    fn title(&self, line: &str, tokens: &mut Tokens) -> Option<Mode> {
        let text = line.trim_start();
        let indent = &line[..line.len() - text.len()];
        let first_word = text.split_whitespace().next().unwrap_or("");

        let mode = if text == "ELF Header:" || text == "File Attributes" {
            Mode::KeyValue
        } else if let Some(value) = text.strip_prefix("Attribute Section:") {
            // `Attribute Section: aeabi`
            tokens.plain(indent);
            tokens.class(HEADER, "Attribute Section:");
            tokens.plain(value);
            return Some(Mode::KeyValue);
        } else if text.starts_with("Symbol table ") {
            // Num: Value Size Type Bind Vis Ndx Name
            Mode::TableHeader { name: Some(7) }
        } else if text.starts_with("Relocation section ") {
            // Offset Info Type Sym.Value Sym.Name + Addend
            Mode::TableHeader { name: Some(4) }
        } else if text.starts_with("Hex dump of section ") {
            Mode::HexDump
        } else if text == "Key to Flags:" {
            Mode::Legend
        } else if text.ends_with(':')
            && (indent.is_empty() || text == "Section to Segment mapping:")
            && !text.starts_with("There ")
            && !is_number(first_word)
        {
            // Other tables, like `Section Headers:` or `Program Headers:`.
            Mode::TableHeader { name: None }
        } else if indent.is_empty() && !is_number(first_word) {
            // Lines between sections, like `Entry point 0x401000`. (Rows of
            // some tables are not indented, but start with a number.)
            words(line, false, tokens);
            return Some(Mode::Prose);
        } else {
            return None;
        };
        tokens.plain(indent);
        // The title, with the names of sections (like `'.symtab'`) as strings.
        let mut rest = text;
        while let Some((start, after)) = rest.split_once('\'') {
            let Some((name, after)) = after.split_once('\'') else {
                break;
            };
            tokens.class(HEADER, start);
            tokens.tag("s", &format!("'{name}'"));
            rest = after;
        }
        tokens.class(HEADER, rest);
        Some(mode)
    }
}

/// `  Entry point address:               0x401000`
fn key_value(line: &str, tokens: &mut Tokens) {
    let text = line.trim_start();
    let Some((key, value)) = text.split_once(':') else {
        return words(line, false, tokens);
    };
    tokens.plain(&line[..line.len() - text.len()]);
    tokens.plain(key);
    tokens.plain(":");
    words(value, false, tokens);
}

/// A row of a table, like `  [ 1] .text  PROGBITS  0000000000401000  00001000`
/// or `     6: 0000000000000000     0 NOTYPE  GLOBAL DEFAULT    2 _start`.
fn row(line: &str, name: Option<usize>, tokens: &mut Tokens) {
    let mut field = 0;
    let mut rest = line;
    while !rest.is_empty() {
        let text = rest.trim_start();
        tokens.plain(&rest[..rest.len() - text.len()]);
        let len = text.find(char::is_whitespace).unwrap_or(text.len());
        let word = &text[..len];
        if name.is_some_and(|name| field >= name) {
            symbol(word, tokens);
        } else {
            words(word, true, tokens);
        }
        field += 1;
        rest = &text[len..];
    }
}

/// A symbol name, or the operator and addend after it in a relocation.
fn symbol(word: &str, tokens: &mut Tokens) {
    // A name truncated by readelf: `d5qcrjykt479b5r4[...]`.
    let (word, elided) = match word.strip_suffix("[...]") {
        Some(word) => (word, "[...]"),
        None => (word, ""),
    };
    let tag = if is_number(word) {
        "n"
    } else if word == "+" || word == "-" {
        "o"
    } else if word.starts_with('.') {
        "s"
    } else {
        "f"
    };
    tokens.tag(tag, word);
    tokens.tag("c", elided);
}

/// Highlight the words of `text`: numbers, names of sections (like `.text`)
/// and quoted strings. In tables, also uppercase words, like `PROGBITS`,
/// `GLOBAL` or the flags `AX`.
fn words(text: &str, table: bool, tokens: &mut Tokens) {
    let is_word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '$');
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let len = if rest.starts_with("[...]") {
            tokens.tag("c", "[...]");
            5
        } else if c == '"' {
            let len = rest[1..].find('"').map_or(rest.len(), |i| i + 2);
            tokens.tag("s", &rest[..len]);
            len
        } else if is_word(c) {
            let len = rest.find(|c| !is_word(c)).unwrap_or(rest.len());
            let word = &rest[..len];
            let enumeration = table
                && word.starts_with(|c: char| c.is_ascii_uppercase())
                && word
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
            let tag = if is_number(word) {
                Some("n")
            } else if word.len() > 1 && word.starts_with('.') {
                Some("s")
            } else if enumeration {
                Some("t")
            } else {
                None
            };
            tokens.push(tag, word);
            len
        } else {
            tokens.plain(&rest[..c.len_utf8()]);
            c.len_utf8()
        };
        rest = &rest[len..];
    }
}

/// `  0x00000000 002e6461 7461002e 74657874 002e7368 ..data..text..sh`: the
/// address, the bytes (in groups of 4), and the bytes as ASCII, which always
/// start at the column 49.
fn hex_dump(line: &str, tokens: &mut Tokens) {
    let text = line.trim_start();
    let indent = &line[..line.len() - text.len()];
    let Some(address) = text
        .split_whitespace()
        .next()
        .filter(|a| a.starts_with("0x"))
    else {
        return words(line, false, tokens);
    };
    tokens.plain(indent);
    tokens.tag("n", address);
    let rest = &text[address.len()..];
    let ascii_start = 49 - (indent.len() + address.len());
    match rest.split_at_checked(ascii_start) {
        Some((bytes, ascii)) => {
            tokens.plain(bytes);
            tokens.tag("s", ascii);
        }
        None => tokens.plain(rest),
    }
}

/// `  W (write), A (alloc), X (execute), M (merge), S (strings), I (info),`
fn legend(line: &str, tokens: &mut Tokens) {
    let mut rest = line;
    while let Some(i) = rest.find(" (") {
        // The flag is the character before ` (`, at the start of a word.
        let flag_start = rest[..i].char_indices().next_back().map_or(i, |(j, _)| j);
        let at_word_start = rest[..flag_start].is_empty() || rest[..flag_start].ends_with(' ');
        if flag_start < i && at_word_start {
            tokens.plain(&rest[..flag_start]);
            tokens.tag("t", &rest[flag_start..i]);
        } else {
            tokens.plain(&rest[..i]);
        }
        tokens.plain(" (");
        rest = &rest[i + 2..];
    }
    tokens.plain(rest);
}

#[cfg(test)]
mod tests {
    use super::super::test_highlight as highlight;

    #[test]
    fn highlights_header() {
        let html = highlight(
            "$ readelf -hA hello\n\
             ELF Header:\n  \
             Magic:   7f 45 4c 46 01\n  \
             Class:                             ELF32\n  \
             Entry point address:               0x200e5\n\
             Attribute Section: aeabi\n\
             File Attributes\n  \
             Tag_conformance: \"2.09\"\n",
        );
        assert!(
            html.contains("<span class=\"term-bold term-bright\">ELF Header:</span>"),
            "{html}"
        );
        assert!(
            html.contains("  Magic:   <a-n>7f</a-n> <a-n>45</a-n>"),
            "{html}"
        );
        assert!(
            html.contains("Class:                             ELF32\n"),
            "{html}"
        );
        assert!(html.contains("<a-n>0x200e5</a-n>"), "{html}");
        assert!(
            html.contains("<span class=\"term-bold term-bright\">Attribute Section:</span> aeabi\n<span class=\"term-bold term-bright\">File Attributes</span>"),
            "{html}"
        );
        assert!(
            html.contains("Tag_conformance: <a-s>&quot;2.09&quot;</a-s>"),
            "{html}"
        );
    }

    #[test]
    fn highlights_tables() {
        let html = highlight(
            "$ readelf -Sls hello\n\
             There are 6 section headers, starting at offset 0x2158:\n\n\
             Section Headers:\n  \
             [Nr] Name              Type             Address           Offset\n       \
             Size              EntSize          Flags  Link  Info  Align\n  \
             [ 1] .text             PROGBITS         0000000000401000  00001000\n       \
             0000000000000027  0000000000000000  AX       0     0     16\n\
             Key to Flags:\n  \
             W (write), A (alloc), X (execute), M (merge), S (strings), I (info),\n\n\
             Entry point 0x401000\n\n \
             Section to Segment mapping:\n  \
             Segment Sections...\n   \
             01     .text\n\n\
             Symbol table '.symtab' contains 7 entries:\n   \
             Num:    Value          Size Type    Bind   Vis      Ndx Name\n     \
             0: 0000000000000000     0 NOTYPE  LOCAL  DEFAULT  UND\n     \
             1: 00000000     0 FILE    LOCAL  DEFAULT  ABS d5qcrjykt479b5r4[...]\n     \
             6: 0000000000000000     0 NOTYPE  GLOBAL DEFAULT    2 _start\n\n\
             Relocation section '.rela.text' at offset 0x350 contains 1 entry:\n  \
             Offset          Info           Type           Sym. Value    Sym. Name + Addend\n\
             00000000000c  000200000001 R_X86_64_64       0000000000000000 .data + 0\n",
        );
        assert!(
            html.contains(
                "There are <a-n>6</a-n> section headers, starting at offset <a-n>0x2158</a-n>:"
            ),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"term-bold term-bright\">Section Headers:</span>"),
            "{html}"
        );
        assert!(
            html.contains("  <span class=\"term-bright\">[Nr] Name              Type"),
            "{html}"
        );
        assert!(
            html.contains("       <span class=\"term-bright\">Size              EntSize"),
            "{html}"
        );
        assert!(
            html.contains(
                "[ <a-n>1</a-n>] <a-s>.text</a-s>             <a-t>PROGBITS</a-t>         \
                 <a-n>0000000000401000</a-n>"
            ),
            "{html}"
        );
        assert!(html.contains("<a-t>AX</a-t>       <a-n>0</a-n>"), "{html}");
        assert!(
            html.contains("  <a-t>W</a-t> (write), <a-t>A</a-t> (alloc)"),
            "{html}"
        );
        assert!(
            html.contains("\nEntry point <a-n>0x401000</a-n>\n"),
            "the legend ends: {html}"
        );
        assert!(
            html.contains(
                " <span class=\"term-bold term-bright\">Section to Segment mapping:</span>\n  <span class=\"term-bright\">Segment Sections...</span>"
            ),
            "{html}"
        );
        assert!(
            html.contains("   <a-n>01</a-n>     <a-s>.text</a-s>"),
            "{html}"
        );
        assert!(
            html.contains(
                "<span class=\"term-bold term-bright\">Symbol table </span><a-s>'.symtab'</a-s><span class=\"term-bold term-bright\"> contains 7 entries:</span>"
            ),
            "{html}"
        );
        assert!(
            html.contains("<a-t>DEFAULT</a-t>  <a-t>UND</a-t>\n"),
            "{html}"
        );
        assert!(
            html.contains("<a-f>d5qcrjykt479b5r4</a-f><a-c>[...]</a-c>"),
            "{html}"
        );
        assert!(html.contains("<a-n>2</a-n> <a-f>_start</a-f>"), "{html}");
        assert!(
            html.contains("<a-t>R_X86_64_64</a-t>       <a-n>0000000000000000</a-n> <a-s>.data</a-s> <a-o>+</a-o> <a-n>0</a-n>"),
            "{html}"
        );
    }

    #[test]
    fn highlights_hex_dump() {
        let html = highlight(
            "$ readelf hello.o -x .shstrtab\n\n\
             Hex dump of section '.shstrtab':\n  \
             0x00000000 002e6461 7461002e 74657874 002e7368 ..data..text..sh\n  \
             0x00000030 7400                                t.\n",
        );
        assert!(
            html.contains("<span class=\"term-bold term-bright\">Hex dump of section </span><a-s>'.shstrtab'</a-s><span class=\"term-bold term-bright\">:</span>"),
            "{html}"
        );
        assert!(
            html.contains("  <a-n>0x00000000</a-n> 002e6461 7461002e 74657874 002e7368 <a-s>..data..text..sh</a-s>"),
            "{html}"
        );
        assert!(
            html.contains(
                "<a-n>0x00000030</a-n> 7400                                <a-s>t.</a-s>"
            ),
            "{html}"
        );
    }
}
