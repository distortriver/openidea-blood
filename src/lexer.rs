//! Splits Blood source into flat tokens. Follows the official grammar
//! (`editors/tree-sitter` in anomalyco/blood) and never fails: broken code
//! still gives tokens, in order and without overlaps.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Comment,
    Doc,
    /// String text with its quotes; escapes and interpolations are tokens of their own.
    Str,
    Escape,
    /// The `$`, `${` and `}` of an interpolation, or the `$` of a quote hole.
    Dollar,
    /// The name in `$name`.
    Hole,
    Number,
    /// The `0` in `pair.0`.
    Index,
    Word,
    /// `r#name`
    RawWord,
    /// `@derive`, `@std.Json`, `@#1f2e`
    Attr,
    Op,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tok {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
}

enum Mode {
    /// Inside `"…"`.
    Str,
    /// Inside `"""` … `"""`.
    Block,
    /// Inside `${…}`, with this many open braces.
    Interp(u32),
}

/// Longest first. `<` and `>` stay single, so `Vec<Vec<u8>>` closes twice.
const OPS: [&str; 18] =
    ["..=", "...", "..", "->", "=>", "==", "!=", "&&", "||", "??", "::", "+=", "-=", "*=", "/=", "%=", "&=", "|="];

pub fn is_word_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

pub fn lex(src: &str) -> Vec<Tok> {
    let mut lx = Lexer { src, b: src.as_bytes(), i: 0, out: Vec::with_capacity(src.len() / 4), modes: Vec::new() };
    if src.starts_with("#!") {
        lx.until_eol(Kind::Comment);
    }
    while lx.i < lx.b.len() {
        match lx.modes.last() {
            Some(Mode::Str) => lx.string_part(false),
            Some(Mode::Block) => lx.string_part(true),
            _ => lx.code(),
        }
    }
    lx.out
}

struct Lexer<'a> {
    src: &'a str,
    b: &'a [u8],
    i: usize,
    out: Vec<Tok>,
    modes: Vec<Mode>,
}

impl Lexer<'_> {
    fn at(&self, i: usize) -> u8 {
        self.b.get(i).copied().unwrap_or(0)
    }

    fn has(&self, i: usize, s: &str) -> bool {
        self.b[i.min(self.b.len())..].starts_with(s.as_bytes())
    }

    /// Emits `start..end` and continues at `end`.
    fn push(&mut self, kind: Kind, start: usize, end: usize) {
        self.i = end;
        if start == end {
            return;
        }
        match self.out.last_mut() {
            Some(t) if t.kind == Kind::Str && kind == Kind::Str && t.end == start => t.end = end,
            _ => self.out.push(Tok { kind, start, end }),
        }
    }

    fn while_word(&self, mut i: usize) -> usize {
        while is_word(self.at(i)) {
            i += 1;
        }
        i
    }

    fn char_end(&self, i: usize) -> usize {
        i + self.src[i..].chars().next().map_or(1, char::len_utf8)
    }

    fn until_eol(&mut self, kind: Kind) {
        let start = self.i;
        let len = self.b[start..].iter().position(|&b| b == b'\n').unwrap_or(self.b.len() - start);
        let end = start + self.src[start..start + len].trim_end_matches('\r').len();
        self.push(kind, start, end);
    }

    fn code(&mut self) {
        let i = self.i;
        match self.b[i] {
            b'/' if self.has(i, "///") => self.until_eol(Kind::Doc),
            b'/' if self.has(i, "//") => self.until_eol(Kind::Comment),
            b'"' => self.open_string(),
            b'\'' => self.char_literal(),
            b'0'..=b'9' => self.number(),
            b'@' => self.attribute(),
            b'$' => {
                self.push(Kind::Dollar, i, i + 1);
                if is_word_start(self.at(i + 1)) {
                    self.push(Kind::Hole, i + 1, self.while_word(i + 1));
                }
            }
            b if is_word_start(b) => self.word(),
            b if b.is_ascii_whitespace() || !b.is_ascii() => self.i = self.char_end(i),
            b => self.op(b),
        }
    }

    fn op(&mut self, b: u8) {
        let i = self.i;
        if let Some(Mode::Interp(depth)) = self.modes.last_mut() {
            match b {
                b'{' => *depth += 1,
                b'}' if *depth == 0 => {
                    self.modes.pop();
                    return self.push(Kind::Dollar, i, i + 1);
                }
                b'}' => *depth -= 1,
                _ => {}
            }
        }
        let len = OPS.iter().find(|op| self.has(i, op)).map_or(1, |op| op.len());
        self.push(Kind::Op, i, i + len);
    }

    fn word(&mut self) {
        let i = self.i;
        let next = self.at(i + 1);
        match self.b[i] {
            b'r' if next == b'"' || next == b'#' => {
                let hashes = self.b[i + 1..].iter().take_while(|&&b| b == b'#').count();
                let quote = i + 1 + hashes;
                if self.at(quote) == b'"' {
                    let close = format!("\"{}", "#".repeat(hashes));
                    let end = self.src[quote + 1..].find(&close).map_or(self.b.len(), |n| quote + 1 + n + close.len());
                    return self.push(Kind::Str, i, end);
                }
                if hashes == 1 && is_word_start(self.at(quote)) {
                    return self.push(Kind::RawWord, i, self.while_word(quote));
                }
            }
            b'b' | b'c' if next == b'"' && !self.has(i + 1, "\"\"\"") => return self.bytes_string(),
            _ => {}
        }
        self.push(Kind::Word, i, self.while_word(i));
    }

    /// `b"…"` and `c"…"`: one line, escapes, no interpolation.
    fn bytes_string(&mut self) {
        let (mut start, mut i) = (self.i, self.i + 2);
        loop {
            match self.at(i) {
                b'"' => return self.push(Kind::Str, start, i + 1),
                0 | b'\n' => return self.push(Kind::Str, start, i),
                b'\\' => {
                    self.push(Kind::Str, start, i);
                    self.escape();
                    start = self.i;
                    i = start;
                }
                _ => i += 1,
            }
        }
    }

    fn open_string(&mut self) {
        let i = self.i;
        if self.has(i, "\"\"\"") && self.rest_of_line_is_blank(i + 3) {
            self.modes.push(Mode::Block);
            self.push(Kind::Str, i, i + 3);
        } else {
            self.modes.push(Mode::Str);
            self.push(Kind::Str, i, i + 1);
        }
    }

    fn rest_of_line_is_blank(&self, i: usize) -> bool {
        self.b[i..].iter().take_while(|&&b| b != b'\n').all(u8::is_ascii_whitespace)
    }

    fn first_on_line(&self, i: usize) -> bool {
        self.b[..i].iter().rev().take_while(|&&b| b != b'\n').all(u8::is_ascii_whitespace)
    }

    /// String text up to the next escape, interpolation or closing quote.
    fn string_part(&mut self, block: bool) {
        let start = self.i;
        let mut i = start;
        while i < self.b.len() {
            match self.b[i] {
                b'"' if !block => {
                    self.modes.pop();
                    return self.push(Kind::Str, start, i + 1);
                }
                b'"' if self.has(i, "\"\"\"") && self.at(i + 3) != b'"' && self.first_on_line(i) => {
                    self.modes.pop();
                    return self.push(Kind::Str, start, i + 3);
                }
                b'\\' => {
                    self.push(Kind::Str, start, i);
                    return self.escape();
                }
                b'$' => {
                    let next = self.at(i + 1);
                    if next == b'$' {
                        self.push(Kind::Str, start, i);
                        return self.push(Kind::Escape, i, i + 2);
                    }
                    if next == b'{' {
                        self.push(Kind::Str, start, i);
                        self.modes.push(Mode::Interp(0));
                        return self.push(Kind::Dollar, i, i + 2);
                    }
                    if is_word_start(next) {
                        self.push(Kind::Str, start, i);
                        self.push(Kind::Dollar, i, i + 1);
                        return self.push(Kind::Hole, i + 1, self.while_word(i + 1));
                    }
                    i += 1;
                }
                _ => i += 1,
            }
        }
        self.push(Kind::Str, start, i);
    }

    /// At a `\`: `\n`, `\x1b`, `\u{1F600}`.
    fn escape(&mut self) {
        let i = self.i;
        let end = match self.at(i + 1) {
            0 | b'\n' | b'\r' => return self.push(Kind::Str, i, i + 1),
            b'x' => (i + 2..i + 4).take_while(|&k| self.at(k).is_ascii_hexdigit()).last().map_or(i + 2, |k| k + 1),
            b'u' if self.at(i + 2) == b'{' => {
                let digits = |b: &&u8| b.is_ascii_hexdigit() || **b == b'+';
                let close = i + 3 + self.b[i + 3..].iter().take_while(digits).count();
                if self.at(close) == b'}' { close + 1 } else { close }
            }
            _ => self.char_end(i + 1),
        };
        self.push(Kind::Escape, i, end);
    }

    fn char_literal(&mut self) {
        let i = self.i;
        let mut end = i + 1;
        while end < self.b.len() && !matches!(self.b[end], b'\'' | b'\n') {
            end = if self.b[end] == b'\\' && end + 1 < self.b.len() {
                self.char_end(end + 1)
            } else {
                self.char_end(end)
            };
            // The longest is `'\u{+10ffff}'`; a lone quote must not take the rest of the line.
            if end - i > 14 {
                return self.push(Kind::Op, i, i + 1);
            }
        }
        if self.at(end) == b'\'' && end > i + 1 {
            self.push(Kind::Str, i, end + 1);
        } else {
            self.push(Kind::Op, i, i + 1);
        }
    }

    fn number(&mut self) {
        let start = self.i;
        let digits = |mut i: usize| {
            while matches!(self.at(i), b'0'..=b'9' | b'_') {
                i += 1;
            }
            i
        };
        // `pair.0.1` is two indexes, not a fraction.
        if self.out.last().is_some_and(|t| t.kind == Kind::Op && t.end == start && self.src[t.start..t.end] == *".") {
            let end = start + self.b[start..].iter().take_while(|b| b.is_ascii_digit()).count();
            return self.push(Kind::Index, start, end);
        }
        let mut i = digits(start);
        if self.at(i) == b'.' && self.at(i + 1).is_ascii_digit() {
            i = digits(i + 1);
        }
        if matches!(self.at(i), b'e' | b'E') {
            let sign = usize::from(matches!(self.at(i + 1), b'+' | b'-'));
            if self.at(i + 1 + sign).is_ascii_digit() {
                i = digits(i + 1 + sign);
            }
        }
        // `0xff`, `1u64`, `2.5f32`
        self.push(Kind::Number, start, self.while_word(i));
    }

    fn attribute(&mut self) {
        let i = self.i;
        if self.at(i + 1) == b'#' {
            return self.push(Kind::Attr, i, self.while_word(i + 2));
        }
        if !is_word_start(self.at(i + 1)) {
            return self.push(Kind::Op, i, i + 1);
        }
        let mut end = self.while_word(i + 1);
        while self.at(end) == b'.' && is_word_start(self.at(end + 1)) {
            end = self.while_word(end + 1);
        }
        self.push(Kind::Attr, i, end);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<(Kind, &str)> {
        lex(src).into_iter().map(|t| (t.kind, &src[t.start..t.end])).collect()
    }

    #[test]
    fn strings_nest_through_interpolation() {
        use Kind::*;
        assert_eq!(
            kinds(r#""a $b ${f("x}", {1})} $$ \n""#),
            [
                (Str, "\"a "),
                (Dollar, "$"),
                (Hole, "b"),
                (Str, " "),
                (Dollar, "${"),
                (Word, "f"),
                (Op, "("),
                (Str, "\"x}\""),
                (Op, ","),
                (Op, "{"),
                (Number, "1"),
                (Op, "}"),
                (Op, ")"),
                (Dollar, "}"),
                (Str, " "),
                (Escape, "$$"),
                (Str, " "),
                (Escape, "\\n"),
                (Str, "\""),
            ]
        );
    }

    #[test]
    fn string_forms() {
        use Kind::*;
        assert_eq!(kinds(r##"r#"a "$b" \"# x"##), [(Str, r##"r#"a "$b" \"#"##), (Word, "x")]);
        assert_eq!(kinds(r#"b"\x1b$a" r#fn"#), [(Str, "b\""), (Escape, "\\x1b"), (Str, "$a\""), (RawWord, "r#fn")]);
        let block = "\"\"\"\n  say \"\"\"hi\"\"\"\n  \"\"\" x";
        assert_eq!(kinds(block), [(Str, &block[..block.len() - 2]), (Word, "x")]);
        // An empty string next to a quote is not a block string.
        assert_eq!(kinds("\"\" // \"\"\"\nx"), [(Str, "\"\""), (Comment, "// \"\"\""), (Word, "x")]);
        assert_eq!(kinds(r"'\'' 'é' '"), [(Str, r"'\''"), (Str, "'é'"), (Op, "'")]);
        assert_eq!(kinds(r#""\u{1F600}\u{""#), [(Str, "\""), (Escape, "\\u{1F600}"), (Escape, "\\u{"), (Str, "\"")]);
    }

    #[test]
    fn numbers_ranges_and_indexes() {
        use Kind::*;
        assert_eq!(kinds("0..n"), [(Number, "0"), (Op, ".."), (Word, "n")]);
        assert_eq!(kinds("t.0.1"), [(Word, "t"), (Op, "."), (Index, "0"), (Op, "."), (Index, "1")]);
        for n in ["0xFF_u8", "1_000u64", "2.5e-3f32", "1e9", "0b1010"] {
            assert_eq!(kinds(n), [(Number, n)]);
        }
        assert_eq!(kinds("1.max"), [(Number, "1"), (Op, "."), (Word, "max")]);
    }

    #[test]
    fn unfinished_code_ends() {
        for src in [
            "\"",
            "\"${",
            "\"\"\"\n",
            "r#\"",
            "'",
            "@",
            "$",
            "b\"\\",
            "\"\\",
            "\\",
            "0x",
            "/",
            "\"\\u{",
            "é",
            "\u{feff}x",
        ] {
            let toks = lex(src);
            assert!(toks.windows(2).all(|w| w[0].end <= w[1].start), "{src:?}");
            assert!(toks.iter().all(|t| t.start < t.end && t.end <= src.len()), "{src:?}");
        }
    }
}
