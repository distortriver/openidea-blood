//! Structure view, folds, and what the gutter can run.

use crate::highlight::Code;
use crate::lexer::Kind;
use openidea_plugin::syntax::{Fold, FoldKind, Highlight, Symbol, SymbolKind};

/// A test or an entry point.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runnable {
    /// 0-based line of the name.
    pub line: u32,
    pub test: bool,
    /// What `blood test` or `blood run` takes: `shop.cart_tests.adds a line`.
    pub target: String,
}

#[derive(Default)]
pub struct Outline {
    pub symbols: Vec<Symbol>,
    pub runnables: Vec<Runnable>,
}

pub fn outline(src: &str) -> Outline {
    let code = Code::new(src);
    let mut parser = Parser { close: matching(&code), code: &code, out: Outline::default(), namespace: "" };
    parser.items(0, code.toks.len(), None);
    parser.out
}

pub fn folds(src: &str) -> Vec<Fold> {
    let code = Code::new(src);
    let starts: Vec<usize> = std::iter::once(0).chain(src.match_indices('\n').map(|(i, _)| i + 1)).collect();
    let line = |offset: usize| (starts.partition_point(|&s| s <= offset) - 1) as u32;
    let mut out = Vec::new();
    for (open, &close) in matching(&code).iter().enumerate() {
        let (start_line, end_line) = (line(code.toks[open].start), line(code.toks[close].start));
        if close > open && start_line < end_line {
            out.push(Fold { start_line, end_line, kind: FoldKind::Region });
        }
    }
    // Comments that fill whole lines, one under another.
    let mut run: Option<(u32, u32)> = None;
    let whole_lines = code.comments.iter().map(|c| line(c.start)).filter(|&l| {
        let text = src[starts[l as usize]..].trim_start_matches([' ', '\t']);
        text.starts_with("//")
    });
    for l in whole_lines.chain([u32::MAX]) {
        run = match run {
            Some((start, end)) if end + 1 == l => Some((start, l)),
            _ => {
                if let Some((start_line, end_line)) = run.filter(|(start, end)| start < end) {
                    out.push(Fold { start_line, end_line, kind: FoldKind::Comment });
                }
                Some((l, l))
            }
        };
    }
    out
}

/// For each opening bracket the index of its pair; every other token maps to itself.
fn matching(code: &Code) -> Vec<usize> {
    let mut close: Vec<usize> = (0..code.toks.len()).collect();
    let mut open = Vec::new();
    for i in 0..code.toks.len() {
        if code.kind(i) != Some(Kind::Op) {
            continue;
        }
        let pair = match code.text(i) {
            "(" | "[" | "{" => {
                open.push(i);
                continue;
            }
            ")" => "(",
            "]" => "[",
            "}" => "{",
            _ => continue,
        };
        // While a line is being typed a bracket may be missing: skip the unclosed ones above the pair.
        if let Some(at) = open.iter().rposition(|&o| code.text(o) == pair) {
            close[open[at]] = i;
            open.truncate(at);
        }
    }
    close
}

struct Parser<'c, 'a> {
    code: &'c Code<'a>,
    close: Vec<usize>,
    out: Outline,
    namespace: &'a str,
}

impl<'a> Parser<'_, 'a> {
    /// Declarations between two tokens, not looking inside bodies.
    fn items(&mut self, mut i: usize, end: usize, parent: Option<usize>) {
        // Where the declaration's attributes and `pub` begin.
        let mut head = None;
        while i < end {
            let code = self.code;
            let word = if code.is_keyword(i) { code.text(i) } else { "" };
            let kind = match word {
                "fn" if parent.is_some() => Some(SymbolKind::Method),
                "fn" | "test" | "prop" => Some(SymbolKind::Function),
                "struct" => Some(SymbolKind::Struct),
                "enum" => Some(SymbolKind::Enum),
                "trait" => Some(SymbolKind::Trait),
                "service" => Some(SymbolKind::Interface),
                "impl" | "layer" => Some(SymbolKind::Class),
                "bundle" => Some(SymbolKind::Module),
                "type" => Some(SymbolKind::TypeAlias),
                "const" => Some(SymbolKind::Constant),
                "namespace" => Some(SymbolKind::Namespace),
                _ => None,
            };
            if let Some(kind) = kind {
                i = self.item(i, end, head.take().unwrap_or(i), word, kind, parent);
                continue;
            }
            if code.kind(i) == Some(Kind::Attr) || matches!(word, "pub" | "priv" | "linear" | "shareable" | "extern") {
                head.get_or_insert(i);
            } else if !code.is_op(i, "(") {
                head = None;
            }
            i = self.close[i] + 1;
        }
    }

    /// Adds the declaration whose keyword is at `at`; returns where the next one can start.
    fn item(
        &mut self,
        at: usize,
        limit: usize,
        head: usize,
        word: &str,
        kind: SymbolKind,
        parent: Option<usize>,
    ) -> usize {
        let code = self.code;
        let (body, end) = self.extent(at, limit);
        let signature_end = body.unwrap_or(end);
        let is_test = matches!(word, "test" | "prop");
        let first = at + 1;
        if first >= end || !(is_test || word == "impl" || code.is_name(first)) {
            return end.max(first);
        }
        let last = match word {
            "impl" => signature_end - 1,
            "test" | "prop" => {
                (first..end).take_while(|&i| !code.is_op(i, "(") && !code.is_op(i, "{")).last().unwrap_or(first)
            }
            _ => code.path_end(first) - 1,
        };
        let name_range = code.toks[first].start..code.toks[last].end;
        let mut name = one_line(&code.src[name_range.clone()]);
        let mut detail = None;
        match word {
            "test" | "prop" => {
                let inside = name.strip_prefix('"').unwrap_or(&name);
                let inside = inside.strip_suffix('"').unwrap_or(inside).to_owned();
                detail = Some(word.to_owned());
                name = match plain_text(&inside) {
                    Some(test) => {
                        self.runnable(first, true, &test);
                        test
                    }
                    None => inside,
                };
            }
            "namespace" => self.namespace = &code.src[name_range.clone()],
            _ if last + 1 < signature_end => {
                let rest = one_line(&code.src[code.toks[last + 1].start..code.toks[signature_end - 1].end]);
                detail = Some(rest.trim_start_matches([':', '=']).trim_start().to_owned());
                if word == "fn" && name == "main" && parent.is_none() {
                    self.runnable(first, false, "main");
                }
            }
            _ => {}
        }
        let range = code.toks[head].start..code.toks[end - 1].end;
        self.out.symbols.push(Symbol { name, detail, kind, range, name_range, parent });
        let this = Some(self.out.symbols.len() - 1);
        if let Some(open) = body {
            let close = if self.close[open] > open { self.close[open] } else { end };
            match word {
                "struct" => self.members(open + 1, close, SymbolKind::Field, this),
                "enum" => self.members(open + 1, close, SymbolKind::EnumMember, this),
                "trait" | "impl" | "service" | "layer" => self.items(open + 1, close, this),
                _ => {}
            }
        }
        end
    }

    fn runnable(&mut self, name: usize, test: bool, target: &str) {
        let start = self.code.toks[name].start;
        let line = self.code.src[..start].matches('\n').count() as u32;
        let target = if self.namespace.is_empty() { target.to_owned() } else { format!("{}.{target}", self.namespace) };
        self.out.runnables.push(Runnable { line, test, target });
    }

    /// The `{` of the body, if there is one, and the end of the declaration, exclusive.
    fn extent(&self, at: usize, limit: usize) -> (Option<usize>, usize) {
        let code = self.code;
        let value_only = matches!(code.text(at), "const" | "type" | "bundle" | "namespace");
        let mut assigned = false;
        let mut i = at + 1;
        while i < limit {
            let continues = i == at + 1
                || matches!(code.text(i), "." | "{" | "where")
                || matches!(code.kind(i), Some(Kind::Op)) && !matches!(code.text(i), "}" | "[" | "(")
                || code.is_keyword(i)
                    && matches!(code.text(i), "needs" | "fails" | "from" | "requires" | "ensures" | "provide")
                || matches!(code.kind(i - 1), Some(Kind::Op))
                    && !matches!(code.text(i - 1), "}" | ")" | "]" | ">" | "?");
            if code.is_op(i, "}") || code.is_op(i, ";") || code.newline_before(i) && !continues {
                break;
            }
            if code.is_op(i, "=") {
                assigned = true;
            }
            let clause = code.is_keyword(i - 1)
                && matches!(
                    code.text(i - 1),
                    "needs" | "fails" | "from" | "requires" | "ensures" | "provide" | "where"
                );
            if code.is_op(i, "{") && !clause && !assigned && !value_only {
                let close = self.close[i];
                return (Some(i), if close > i { close + 1 } else { limit });
            }
            i = self.close[i] + 1;
        }
        (None, i.min(limit).max(at + 1))
    }

    /// Fields or variants directly inside a body.
    fn members(&mut self, mut i: usize, end: usize, kind: SymbolKind, parent: Option<usize>) {
        let code = self.code;
        while i < end {
            let is_member = code.is_name(i)
                && match kind {
                    SymbolKind::Field => code.is_op(i + 1, ":"),
                    _ => code.roles[i] == Highlight::Constant,
                };
            if !is_member {
                i = self.close[i] + 1;
                continue;
            }
            let start = i;
            i += 1;
            while i < end && !code.is_op(i, ",") {
                let same_member = !code.newline_before(i)
                    || matches!(code.kind(i - 1), Some(Kind::Op)) && matches!(code.text(i - 1), ":" | "=" | "|" | "->");
                if !same_member {
                    break;
                }
                i = self.close[i] + 1;
            }
            i = i.min(end);
            let after = if kind == SymbolKind::Field { start + 2 } else { start + 1 };
            let detail = (after < i).then(|| one_line(&code.src[code.toks[after].start..code.toks[i - 1].end]));
            self.out.symbols.push(Symbol {
                name: code.text(start).to_owned(),
                detail,
                kind,
                range: code.toks[start].start..code.toks[i - 1].end,
                name_range: code.toks[start].start..code.toks[start].end,
                parent,
            });
        }
    }
}

/// Collapses line breaks and cuts what no tree row could show.
fn one_line(text: &str) -> String {
    let code_only = text.lines().map(|l| l.split(" //").next().unwrap_or_default());
    let mut out = code_only.flat_map(str::split_whitespace).collect::<Vec<_>>().join(" ");
    if let Some((cut, _)) = out.char_indices().nth(160) {
        out.truncate(cut);
        out.push('…');
    }
    out
}

/// The text of a string literal's inside, or `None` when it is not known before it runs.
fn plain_text(literal: &str) -> Option<String> {
    let mut out = String::with_capacity(literal.len());
    let mut chars = literal.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next()? {
                c @ ('"' | '\'' | '\\') => c,
                _ => return None,
            },
            '$' if chars.next() == Some('$') => '$',
            '$' => return None,
            c => c,
        });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = r#"namespace shop.cart

/// A line item.
/// With a doc.
@derive(Copy, Eq)
pub struct Line {
    pub sku: str
    qty: u64 = 1, note: str
}

pub enum Status {
    Open
    Paid { at: u64 }
}

const MAX: u64 =
    100

pub fn Line.total(l: Line) -> u64 needs { A } fails { E } {
    if l.qty > 1 { fn_like() }
}

service Clock { fn now() -> u64 }
impl Show for Line {
    fn show(l: Line) -> str { "x" }
}

pub fn main() { }

test "adds \"one\"" { assert true }
test "has $x" { }
"#;

    #[test]
    fn symbols() {
        let out = outline(SRC);
        let rows: Vec<String> = out
            .symbols
            .iter()
            .map(|s| {
                let indent = if s.parent.is_some() { "  " } else { "" };
                format!("{indent}{} {}|{}", s.kind.name(), s.name, s.detail.as_deref().unwrap_or(""))
            })
            .collect();
        assert_eq!(
            rows,
            [
                "namespace shop.cart|",
                "struct Line|",
                "  field sku|str",
                "  field qty|u64 = 1",
                "  field note|str",
                "enum Status|",
                "  enum-member Open|",
                "  enum-member Paid|{ at: u64 }",
                "constant MAX|u64 = 100",
                "function Line.total|(l: Line) -> u64 needs { A } fails { E }",
                "interface Clock|",
                "  method now|() -> u64",
                "class Show for Line|",
                "  method show|(l: Line) -> str",
                "function main|()",
                "function adds \"one\"|test",
                "function has $x|test",
            ]
        );
        let line = &out.symbols[1];
        assert!(SRC[line.range.clone()].starts_with("@derive") && SRC[line.range.clone()].ends_with('}'));
        assert_eq!(&SRC[line.name_range.clone()], "Line");
    }

    #[test]
    fn runnables() {
        let line_of = |needle: &str| SRC[..SRC.find(needle).unwrap()].matches('\n').count() as u32;
        assert_eq!(
            outline(SRC).runnables,
            [
                Runnable { line: line_of("pub fn main"), test: false, target: "shop.cart.main".into() },
                Runnable { line: line_of("test \"adds"), test: true, target: "shop.cart.adds \"one\"".into() },
            ]
        );
    }

    #[test]
    fn folding() {
        let folds: Vec<_> = folds(SRC).iter().map(|f| (f.start_line, f.end_line, f.kind)).collect();
        assert!(folds.contains(&(5, 8, FoldKind::Region)), "{folds:?}");
        assert!(folds.contains(&(2, 3, FoldKind::Comment)), "{folds:?}");
        assert_eq!(folds.iter().filter(|f| f.2 == FoldKind::Comment).count(), 1);
    }

    #[test]
    fn unfinished_declarations_do_not_panic() {
        for src in [
            "fn",
            "pub fn f(",
            "struct S {",
            "enum E { A(",
            "test",
            "test \"",
            "impl",
            "impl X for",
            "}",
            "type T =",
            "layer L: S {",
            "fn f() needs {",
        ] {
            outline(src);
            folds(src);
        }
        // An open brace must not swallow what is declared after it.
        assert!(outline("fn a() { (\n}\nfn b() { }").symbols.len() == 2);
    }
}
