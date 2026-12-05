//! The output of objdump (GNU's or LLVM's) disassembling code: addresses,
//! instruction bytes, mnemonics, operands, symbols and comments.

use super::{HEADER, Output, is_number};
use crate::highlight::tokens::Tokens;

pub struct Objdump;

impl Output for Objdump {
    fn line(&mut self, line: &str, tokens: &mut Tokens) {
        if let Some(i) = line.find("file format ") {
            // `hello.o:     file format elf64-x86-64`
            let (start, format) = line.split_at(i + "file format ".len());
            tokens.plain(start);
            tokens.tag("t", format);
        } else if let Some(section) = line.strip_prefix("Disassembly of section ") {
            tokens.class(HEADER, "Disassembly of section ");
            let name = section.strip_suffix(':').unwrap_or(section);
            tokens.tag("s", name);
            tokens.class(HEADER, &section[name.len()..]);
        } else if !(symbol(line, tokens) || instruction(line, tokens)) {
            tokens.plain(line);
        }
    }
}

/// The start of a symbol: `0000000000401000 <_start>:`.
fn symbol(line: &str, tokens: &mut Tokens) -> bool {
    let Some((address, label)) = line.split_once(' ') else {
        return false;
    };
    if !(is_hex(address) && label.starts_with('<') && label.ends_with(">:")) {
        return false;
    }
    tokens.tag("n", address);
    tokens.plain(" ");
    tokens.tag("tt", label);
    true
}

/// An instruction: `   4:    48 89 f8                 mov    rax,rdi`, or the
/// continuation of the bytes of the previous one: `  11:    00 00 00`.
fn instruction(line: &str, tokens: &mut Tokens) -> bool {
    let rest = line.trim_start();
    let indent = &line[..line.len() - rest.len()];
    let Some((address, rest)) = rest.split_once(':') else {
        return false;
    };
    if indent.is_empty() || !is_hex(address) {
        return false;
    }
    tokens.plain(indent);
    tokens.tag("n", address);
    tokens.plain(":");

    // The bytes, as groups of hex digits (like `48 89 f8` or `91000400`)
    // separated by a single space, and separated from the mnemonic by more
    // whitespace.
    let mut rest = skip_whitespace(rest, tokens);
    let mut first = true;
    loop {
        let sep = if first {
            0
        } else if rest.starts_with(' ') && !rest[1..].starts_with([' ', '\t']) {
            1
        } else {
            break;
        };
        let group = &rest[sep..];
        let len = group
            .find(|c: char| !c.is_ascii_hexdigit())
            .unwrap_or(group.len());
        let ends = group[len..].is_empty() || group[len..].starts_with([' ', '\t']);
        if len == 0 || len % 2 != 0 || !ends {
            break;
        }
        tokens.plain(&rest[..sep]);
        tokens.tag("c", &group[..len]);
        rest = &group[len..];
        first = false;
    }

    // The mnemonic, with its prefixes (like `rep stos` or `gs ins`).
    let mut rest = skip_whitespace(rest, tokens);
    loop {
        let len = word_len(rest);
        let mnemonic = &rest[..len];
        tokens.tag("k", mnemonic);
        rest = &rest[len..];
        if !(PREFIXES.contains(&mnemonic) && rest.starts_with(' ') && word_len(&rest[1..]) > 0) {
            break;
        }
        tokens.plain(" ");
        rest = &rest[1..];
    }

    operands(rest, tokens);
    true
}

const PREFIXES: &[&str] = &[
    "lock", "rep", "repe", "repz", "repne", "repnz", "cs", "ds", "es", "fs", "gs", "ss", "data16",
    "addr32", "notrack", "bnd",
];

/// The operands of an instruction, and its comment.
fn operands(mut rest: &str, tokens: &mut Tokens) {
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        let len = if c == '<' {
            // A symbol: `<_start+0x6>`.
            let len = rest.find('>').map_or(rest.len(), |i| i + 1);
            tokens.tag("f", &rest[..len]);
            len
        } else if rest.starts_with("//")
            || (matches!(c, '#' | '@' | ';') && (after.is_empty() || after.starts_with(' ')))
        {
            // A comment: `# 0x68` in x86, `@ imm = #-0x2` in ARM (LLVM), or
            // `// #1` in AArch64.
            tokens.tag("c", rest);
            rest.len()
        } else if c == '#' || c == '-' || c.is_ascii_digit() {
            // A number, maybe an immediate in ARM: `#0x1` or `#-0x2`.
            let start = match c {
                '#' if after.starts_with('-') => 2,
                '#' | '-' => 1,
                _ => 0,
            };
            let len = start + word_len(&rest[start..]);
            if is_number(&rest[start..len]) {
                tokens.tag("n", &rest[..len]);
                len
            } else {
                tokens.plain(&rest[..1]);
                1
            }
        } else if c.is_ascii_alphabetic() || c == '_' || c == '%' || c == '.' {
            let len = 1 + word_len(after);
            let word = &rest[..len];
            let tag = if is_register(word.trim_start_matches('%')) {
                Some("t")
            } else if SIZES.contains(&word) {
                Some("k")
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

/// The sizes of memory operands in Intel syntax: `BYTE PTR [rdi]`.
const SIZES: &[&str] = &[
    "BYTE", "WORD", "DWORD", "QWORD", "TBYTE", "XMMWORD", "YMMWORD", "ZMMWORD", "PTR",
];

/// Whether `word` is a x86, ARM or AArch64 register.
fn is_register(word: &str) -> bool {
    // A prefix followed by a number in `range`, then maybe a suffix.
    let numbered = |prefix: &str, range: std::ops::RangeInclusive<u32>, suffixes: &[&str]| {
        word.strip_prefix(prefix).is_some_and(|rest| {
            let digits = rest
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(rest.len());
            let (n, suffix) = rest.split_at(digits);
            !n.is_empty()
                && n.parse().is_ok_and(|n| range.contains(&n))
                && (suffix.is_empty() || suffixes.contains(&suffix))
        })
    };
    // x86 general purpose registers: rax, eax, ax, al, ah, ...
    let legacy = ["a", "b", "c", "d"].iter().any(|r| {
        [
            format!("r{r}x"),
            format!("e{r}x"),
            format!("{r}x"),
            format!("{r}l"),
            format!("{r}h"),
        ]
        .contains(&word.to_string())
    }) || ["si", "di", "bp", "sp", "ip"].iter().any(|r| {
        [
            format!("r{r}"),
            format!("e{r}"),
            r.to_string(),
            format!("{r}l"),
        ]
        .contains(&word.to_string())
    });
    legacy
        || numbered("r", 8..=15, &["b", "w", "d"])
        || numbered("xmm", 0..=31, &[])
        || numbered("ymm", 0..=31, &[])
        || numbered("zmm", 0..=31, &[])
        || numbered("cr", 0..=15, &[])
        || numbered("dr", 0..=15, &[])
        || ["cs", "ds", "es", "fs", "gs", "ss"].contains(&word)
        // ARM and AArch64.
        || numbered("r", 0..=7, &[])
        || numbered("x", 0..=30, &[])
        || numbered("w", 0..=30, &[])
        || numbered("v", 0..=31, &[])
        || numbered("q", 0..=31, &[])
        || numbered("d", 0..=31, &[])
        || numbered("s", 0..=31, &[])
        || ["lr", "pc", "fp", "xzr", "wzr", "wsp"].contains(&word)
}

fn is_hex(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The length of the word at the start of `s`, like a mnemonic (`rex.W`) or a
/// register.
fn word_len(s: &str) -> usize {
    s.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
        .unwrap_or(s.len())
}

fn skip_whitespace<'a>(s: &'a str, tokens: &mut Tokens) -> &'a str {
    let rest = s.trim_start();
    tokens.plain(&s[..s.len() - rest.len()]);
    rest
}

#[cfg(test)]
mod tests {
    use super::super::test_highlight as highlight;

    #[test]
    fn highlights_x86() {
        let html = highlight(
            "$ objdump -d -M intel hello.o\n\n\
             hello.o:     file format elf64-x86-64\n\n\n\
             Disassembly of section .text:\n\n\
             0000000000000000 <_start>:\n   \
             a:   48 8d 35 13 00 00 00    lea    rsi,[rip+0x13]        # 24 <hello>\n  \
             11:   00 00 00\n  \
             17:   48 0f 43 05 49 00 00    cmovae rax,QWORD PTR [rip+0x49]\n  \
             25:   65 6c                   gs ins BYTE PTR es:[rdi],dx\n",
        );
        assert!(
            html.contains("file format <a-t>elf64-x86-64</a-t>"),
            "{html}"
        );
        assert!(
            html.contains("<span class=\"term-bold term-bright\">Disassembly of section </span><a-s>.text</a-s><span class=\"term-bold term-bright\">:</span>"),
            "{html}"
        );
        assert!(
            html.contains("<a-n>0000000000000000</a-n> <a-tt>&lt;_start&gt;:</a-tt>"),
            "{html}"
        );
        assert!(
            html.contains(
                "   <a-n>a</a-n>:   <a-c>48</a-c> <a-c>8d</a-c> <a-c>35</a-c> <a-c>13</a-c> \
                 <a-c>00</a-c> <a-c>00</a-c> <a-c>00</a-c>    <a-k>lea</a-k>    \
                 <a-t>rsi</a-t>,[<a-t>rip</a-t>+<a-n>0x13</a-n>]        \
                 <a-c># 24 &lt;hello&gt;</a-c>"
            ),
            "{html}"
        );
        assert!(
            html.contains("  <a-n>11</a-n>:   <a-c>00</a-c> <a-c>00</a-c> <a-c>00</a-c>\n"),
            "{html}"
        );
        assert!(
            html.contains("<a-k>QWORD</a-k> <a-k>PTR</a-k> [<a-t>rip</a-t>"),
            "{html}"
        );
        assert!(
            html.contains("<a-k>gs</a-k> <a-k>ins</a-k> <a-k>BYTE</a-k>"),
            "{html}"
        );
        assert!(
            html.contains("<a-t>es</a-t>:[<a-t>rdi</a-t>],<a-t>dx</a-t>"),
            "{html}"
        );
    }

    #[test]
    fn highlights_arm() {
        let html = highlight(
            "$ cargo objdump --target thumbv6m-none-eabi -- --disassemble=_start\n    \
             Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.01s\n\n\
             000200e4 <_start>:\n   \
             200e4: b580         \tpush\t{r7, lr}\n   \
             200e8: e7ff         \tb\t0x200ea <_start+0x6>    @ imm = #-0x2\n\
             $ aarch64-linux-gnu-objdump -b binary -maarch64 -D dump.bin\n   \
             0:   91000400        add     x0, x0, #0x1\n",
        );
        assert!(
            html.contains("<span class=\"term-bold term-green\">    Finished</span>"),
            "{html}"
        );
        assert!(
            html.contains(
                "<a-c>b580</a-c>         \t<a-k>push</a-k>\t{<a-t>r7</a-t>, <a-t>lr</a-t>}"
            ),
            "{html}"
        );
        assert!(
            html.contains(
                "<a-k>b</a-k>\t<a-n>0x200ea</a-n> <a-f>&lt;_start+0x6&gt;</a-f>    \
                 <a-c>@ imm = #-0x2</a-c>"
            ),
            "{html}"
        );
        assert!(
            html.contains(
                "<a-c>91000400</a-c>        <a-k>add</a-k>     \
                 <a-t>x0</a-t>, <a-t>x0</a-t>, <a-n>#0x1</a-n>"
            ),
            "{html}"
        );
    }
}
