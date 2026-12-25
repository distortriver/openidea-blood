//! Gives every token a highlight category. Most Blood keywords are contextual
//! (`from`, `all`, `layer` and `type` are fine names), so a word is a keyword
//! only where the official grammar reads it as one.

use crate::lexer::{Kind, Tok, lex};
use openidea_plugin::syntax::{Highlight, Token};

const SCALARS: [&str; 13] = ["bool", "str", "u8", "u16", "u32", "u64", "i8", "i16", "i32", "i64", "f16", "f32", "f64"];

/// Operators that can only stand after a value.
const BINARY: [&str; 25] = [
    "=", "==", "!=", "<", ">", "+", "*", "/", "%", "&", "^", "&&", "??", "::", "..", "..=", "+=", "-=", "*=", "/=",
    "%=", "&=", "|=", "=>", "->",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Body {
    Enum,
    Brace,
    Other,
}

/// The tokens that are not comments, each with its category.
pub struct Code<'a> {
    pub src: &'a str,
    pub toks: Vec<Tok>,
    pub roles: Vec<Highlight>,
    pub comments: Vec<Tok>,
}

pub fn highlights(src: &str) -> Vec<Token> {
    let code = Code::new(src);
    let kind = |t: &Tok| if t.kind == Kind::Doc { Highlight::DocComment } else { Highlight::Comment };
    let mut out: Vec<Token> = Vec::with_capacity(code.toks.len() + code.comments.len());
    let mut comments = code.comments.iter().peekable();
    for (t, &role) in code.toks.iter().zip(&code.roles) {
        while let Some(c) = comments.next_if(|c| c.start < t.start) {
            out.push(Token { range: c.start..c.end, kind: kind(c) });
        }
        match out.last_mut() {
            // `})` and `"…"` pieces need not cross to the IDE one by one.
            Some(last) if last.kind == role && last.range.end == t.start => last.range.end = t.end,
            _ => out.push(Token { range: t.start..t.end, kind: role }),
        }
    }
    out.extend(comments.map(|c| Token { range: c.start..c.end, kind: kind(c) }));
    out
}

impl<'a> Code<'a> {
    pub fn new(src: &'a str) -> Self {
        let (comments, toks): (Vec<Tok>, Vec<Tok>) =
            lex(src).into_iter().partition(|t| matches!(t.kind, Kind::Comment | Kind::Doc));
        let mut code = Code { src, roles: Vec::with_capacity(toks.len()), toks, comments };
        code.classify();
        code
    }

    pub fn text(&self, i: usize) -> &'a str {
        self.toks.get(i).map_or("", |t| &self.src[t.start..t.end])
    }

    pub fn kind(&self, i: usize) -> Option<Kind> {
        self.toks.get(i).map(|t| t.kind)
    }

    pub fn is_op(&self, i: usize, op: &str) -> bool {
        self.kind(i) == Some(Kind::Op) && self.text(i) == op
    }

    pub fn is_name(&self, i: usize) -> bool {
        matches!(self.kind(i), Some(Kind::Word | Kind::RawWord))
    }

    pub fn is_keyword(&self, i: usize) -> bool {
        self.kind(i) == Some(Kind::Word) && self.roles.get(i) == Some(&Highlight::Keyword)
    }

    pub fn newline_before(&self, i: usize) -> bool {
        i == 0 || i >= self.toks.len() || self.src[self.toks[i - 1].end..self.toks[i].start].contains('\n')
    }

    /// No space between this token and the next.
    fn touches_next(&self, i: usize) -> bool {
        i + 1 < self.toks.len() && self.toks[i].end == self.toks[i + 1].start
    }

    fn classify(&mut self) {
        let mut bodies: Vec<Body> = Vec::new();
        let mut enum_ahead = false;
        // Names an earlier token already settled: `fn Line.total`, `std.sys.Fs`.
        let mut settled: Vec<Highlight> = Vec::new();
        for i in 0..self.toks.len() {
            if let Some(role) = settled.pop() {
                self.roles.push(role);
                continue;
            }
            let role = match self.toks[i].kind {
                Kind::Str => Highlight::String,
                Kind::Escape | Kind::Dollar => Highlight::Escape,
                Kind::Number | Kind::Index => Highlight::Number,
                Kind::Attr => Highlight::Attribute,
                Kind::Hole => Highlight::Variable,
                Kind::Op => match self.text(i) {
                    "{" => {
                        bodies.push(if std::mem::take(&mut enum_ahead) { Body::Enum } else { Body::Brace });
                        Highlight::Punctuation
                    }
                    "(" | "[" => {
                        bodies.push(Body::Other);
                        Highlight::Punctuation
                    }
                    "}" | ")" | "]" => {
                        bodies.pop();
                        Highlight::Punctuation
                    }
                    "," | ";" | ":" | "." => Highlight::Punctuation,
                    _ => Highlight::Operator,
                },
                Kind::Word if self.reads_as_keyword(i) => {
                    let word = self.text(i);
                    enum_ahead |= word == "enum";
                    settled = self.declared_name(i + 1, word);
                    match word {
                        "self" => Highlight::SelfVariable,
                        "Self" => Highlight::Type,
                        _ => Highlight::Keyword,
                    }
                }
                Kind::Word | Kind::RawWord => {
                    let mut path = self.path_roles(i, bodies.last().copied());
                    let first = path.remove(0);
                    path.reverse();
                    settled = path;
                    first
                }
                Kind::Comment | Kind::Doc => unreachable!("comments are kept apart"),
            };
            self.roles.push(role);
        }
    }

    /// Ends a value, so that an operator or a clause can follow. Only for tokens before the current one.
    fn ends_value(&self, i: usize) -> bool {
        match self.toks[i].kind {
            // `Vec<T> from`, but not `limit > from`.
            Kind::Op if self.text(i) == ">" => i > 0 && self.touches_next(i - 1),
            Kind::Op => matches!(self.text(i), ")" | "]" | "}" | "?"),
            Kind::Word => self.roles[i] != Highlight::Keyword || matches!(self.text(i), "true" | "false"),
            Kind::Dollar | Kind::Attr => false,
            _ => true,
        }
    }

    fn reads_as_keyword(&self, i: usize) -> bool {
        let word = self.text(i);
        let prev = i.checked_sub(1);
        if prev.is_some_and(|p| self.is_op(p, ".")) || self.is_op(i + 1, ":") {
            return false;
        }
        let next = self.text(i + 1);
        let next_kind = self.kind(i + 1);
        let next_op = next_kind == Some(Kind::Op);
        let line_start = self.newline_before(i);
        let after_value = prev.is_some_and(|p| self.ends_value(p));
        // A name follows, not the rest of an expression such as `type is .A`.
        let names_next = self.is_name(i + 1)
            && !self.newline_before(i + 1)
            && !matches!(next, "is" | "in" | "as" | "catch" | "where" | "needs" | "fails" | "from" | "else");
        // The word itself is a value here: `from.len()`, `f(all)`, `scope = 1`.
        let is_value = next_kind.is_none()
            || next_op
                && (matches!(next, ")" | "]" | "}" | "," | ";" | "?")
                    || BINARY.contains(&next)
                    || next == "." && self.touches_next(i));
        let starts_item = line_start
            || prev.is_some_and(|p| {
                matches!(self.text(p), "pub" | "priv" | "shareable" | "extern" | "linear" | ";" | "{" | "}" | ")")
                    || self.kind(p) == Some(Kind::Attr)
            });
        let starts_expr = line_start
            || prev.is_some_and(|p| {
                matches!(
                    self.text(p),
                    "{" | "}"
                        | ";"
                        | ":"
                        | "="
                        | "+"
                        | ","
                        | "("
                        | "["
                        | "=>"
                        | "??"
                        | "return"
                        | "break"
                        | "else"
                        | "move"
                        | "try"
                        | "defer"
                        | "errdefer"
                        | "${"
                )
            });
        match word {
            "namespace" | "struct" | "enum" | "const" | "fn" | "let" | "mut" | "move" | "if" | "else" | "match"
            | "loop" | "while" | "for" | "continue" | "return" | "break" | "requires" | "ensures" | "priv" | "true"
            | "false" | "self" | "Self" => true,
            "pub" => next_kind == Some(Kind::Attr) || self.is_name(i + 1),
            "test" | "prop" => next_kind == Some(Kind::Str),
            "type" | "trait" | "service" | "layer" | "bundle" => starts_item && names_next,
            "impl" => starts_item && (names_next || next == "<"),
            "linear" => matches!(next, "struct" | "enum"),
            "shareable" => matches!(next, "service" | "extern"),
            "extern" => next == "service",
            "default" => after_value && names_next,
            "is" | "as" | "in" => after_value && !is_value,
            "where" => after_value && !is_value && next != "{",
            // `|| fails { E }` ends its parameters with a bar.
            "needs" => (after_value || prev.is_some_and(|p| matches!(self.text(p), "|" | "||"))) && next == "{",
            "fails" | "from" => {
                (after_value || prev.is_some_and(|p| matches!(self.text(p), "|" | "||"))) && (next == "{" || names_next)
            }
            "catch" => after_value && next == "{",
            "defer" | "errdefer" | "try" => !is_value && (line_start || !after_value || starts_expr),
            "fail" | "assert" => !is_value && next != "{" && (line_start || !after_value || starts_expr),
            "provide" => next == "{",
            "fork" | "all" | "race" | "race_ok" | "quote" => next == "{" && starts_expr,
            "scope" => starts_expr && next == "{" || next == "(" && self.text(i + 2) == "max_concurrency",
            "with_timeout" => next == "(" && starts_expr,
            "dyn" => names_next,
            "view" => {
                let type_ahead = names_next || next_kind == Some(Kind::Dollar);
                let open_ahead = matches!(next, "[" | "(" | "|" | "||") && !self.touches_next(i);
                (!after_value || line_start) && (type_ahead || open_ahead)
            }
            _ => false,
        }
    }

    /// The end of the dotted path starting at `i`, exclusive.
    pub fn path_end(&self, i: usize) -> usize {
        let mut end = i + 1;
        while self.is_op(end, ".") && self.is_name(end + 1) && self.touches_next(end - 1) && self.touches_next(end) {
            end += 2;
        }
        end
    }

    /// Categories of the tokens a declaration keyword names, last one first.
    fn declared_name(&self, start: usize, keyword: &str) -> Vec<Highlight> {
        let last = match keyword {
            "fn" => Highlight::Function,
            "struct" | "enum" | "trait" | "service" | "layer" | "bundle" | "type" => Highlight::Type,
            "const" => Highlight::Constant,
            "namespace" => Highlight::Namespace,
            _ => return Vec::new(),
        };
        if !self.is_name(start) {
            return Vec::new();
        }
        let mut roles = vec![last];
        for i in (start..self.path_end(start) - 1).rev() {
            roles.push(match self.kind(i) {
                Some(Kind::Op) => Highlight::Punctuation,
                _ if starts_upper(self.text(i)) => Highlight::Type,
                _ => Highlight::Namespace,
            });
        }
        roles
    }

    /// Categories of a dotted path used in code, first token first.
    fn path_roles(&self, start: usize, body: Option<Body>) -> Vec<Highlight> {
        let end = self.path_end(start);
        let last = end - 1;
        let called = self.is_called(last);
        let prev = start.checked_sub(1);
        let after = |ops: &[&str]| prev.is_some_and(|p| ops.contains(&self.text(p)));
        let is_type = after(&["->", "<", "view", "dyn"]);
        let word = self.text(start);

        if after(&["."]) {
            // `.Some(x)` with nothing before the dot, against `make().field`.
            let dot = start - 1;
            let implicit = dot == 0 || !self.ends_value(dot - 1) || self.newline_before(dot) && starts_upper(word);
            let first = match () {
                () if implicit || starts_upper(word) => Highlight::Constant,
                () if called && start == last => Highlight::FunctionCall,
                () => Highlight::Property,
            };
            return self.member_roles(start, first, false, called, is_type);
        }
        if body == Some(Body::Enum) && start == last && !after(&["("]) {
            return vec![Highlight::Constant];
        }
        if start == last {
            let role = match () {
                // `<T: Show>`
                () if self.is_op(start + 1, ":") && starts_upper(word) => Highlight::Type,
                () if self.is_op(start + 1, ":") => match body {
                    // `Point { x: 1 }` and struct fields, not `let x: u64` or `f(x: 1)`.
                    Some(Body::Brace) if !after(&["let", "mut", "move", "view", "for"]) => Highlight::Property,
                    _ => Highlight::Variable,
                },
                () if SCALARS.contains(&word) || matches!(word, "simd" | "buf") && self.is_op(start + 1, "<") => {
                    Highlight::Builtin
                }
                () if is_constant(word) && !is_type => Highlight::Constant,
                () if starts_upper(word) => Highlight::Type,
                () if called => Highlight::FunctionCall,
                () => Highlight::Variable,
            };
            return vec![role];
        }
        // A type at the end of the path means that what stands before it are namespaces.
        let namespaces =
            word == "std" || (start..end).step_by(2).any(|i| starts_upper(self.text(i))) && !starts_upper(word);
        let first = match () {
            () if starts_upper(word) => Highlight::Type,
            () if namespaces => Highlight::Namespace,
            () => Highlight::Variable,
        };
        self.member_roles(start, first, namespaces, called, is_type)
    }

    fn member_roles(
        &self,
        start: usize,
        first: Highlight,
        mut namespaces: bool,
        called: bool,
        is_type: bool,
    ) -> Vec<Highlight> {
        let last = self.path_end(start) - 1;
        let mut roles = vec![first];
        for i in start + 1..=last {
            let word = self.text(i);
            roles.push(match () {
                () if self.kind(i) == Some(Kind::Op) => Highlight::Punctuation,
                () if starts_upper(word) => {
                    namespaces = false;
                    let after_type = starts_upper(self.text(i - 2));
                    if !is_type && (is_constant(word) || after_type) { Highlight::Constant } else { Highlight::Type }
                }
                () if i == last && called => Highlight::FunctionCall,
                () if i < last && namespaces => Highlight::Namespace,
                () => Highlight::Property,
            });
        }
        roles
    }

    /// `f(`, `f<T>(` and the tagged string `std.url"…"`.
    fn is_called(&self, i: usize) -> bool {
        if self.is_op(i + 1, "(") {
            return !self.newline_before(i + 1);
        }
        if self.kind(i + 1) == Some(Kind::Str) {
            return self.touches_next(i) && self.src[self.toks[i + 1].start..].starts_with('"');
        }
        if !self.is_op(i + 1, "<") || !self.touches_next(i) {
            return false;
        }
        let mut depth = 0i32;
        // ponytail: type arguments longer than 64 tokens are not recognised
        for j in i + 1..(i + 64).min(self.toks.len()) {
            match (self.kind(j), self.text(j)) {
                (Some(Kind::Op), "<") => depth += 1,
                (Some(Kind::Op), ">") => {
                    depth -= 1;
                    if depth == 0 {
                        return self.is_op(j + 1, "(") && self.touches_next(j);
                    }
                }
                (Some(Kind::Op), "," | "." | "(" | ")" | "[" | "]" | "->" | "|" | ";") => {}
                (Some(Kind::Word | Kind::RawWord | Kind::Number), _) => {}
                _ => return false,
            }
        }
        false
    }
}

pub fn starts_upper(word: &str) -> bool {
    word.strip_prefix("r#").unwrap_or(word).starts_with(|c: char| c.is_ascii_uppercase())
}

/// `MAX_LINES`, but not the type parameter `T`.
fn is_constant(word: &str) -> bool {
    word.len() > 1 && starts_upper(word) && !word.bytes().any(|b| b.is_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words of `src` with this category.
    fn words(src: &str, kind: Highlight) -> Vec<&str> {
        let code = Code::new(src);
        (0..code.toks.len()).filter(|&i| code.roles[i] == kind).map(|i| code.text(i)).collect()
    }

    #[test]
    fn contextual_words_stay_names() {
        let names = r#"
            let from = all + race
            from.len()
            f(scope, type: 1, default: in_)
            if all { x }
            match fork { _ => view[0] }
            let type = std.r#test
            x.move(is)
            if a == race && all { b }
            if limit > from { c }
        "#;
        assert_eq!(words(names, Highlight::Keyword), ["let", "if", "match", "let", "if", "if"]);
    }

    #[test]
    fn contextual_words_are_keywords() {
        let src = r#"
            pub shareable extern service Libc default Real { fn open(p: view str) -> Fd needs { A } fails { E } from p }
            layer Mem: Fs needs { A } { let x = 1 }
            type Id = u64 where x > 0
            impl<T: Show> Show for Box<T> { }
            linear struct Fd { n: u64 }
            fn f() { try { g()? } catch { E { .. } => fail .Bad } }
            fn g() {
                defer close(x)
                for i in mut xs { if i is .Some(v) { fork { run() } } }
                let r = race { a(), Q { value: quote { "" } } }
                scope(max_concurrency = 4) { all { a() } }
                if provide { Host } { match try g() { _ => assert x == 1 } } { }
            }
            prop "p" (n: u64) where n > 0 { }
        "#;
        let expected = "pub shareable extern service default fn view needs fails from layer needs let type where impl for \
                        linear struct fn try catch fail fn defer for in mut if is fork let race quote scope all if provide \
                        match try assert prop where";
        assert_eq!(words(src, Highlight::Keyword).join(" "), expected.split_whitespace().collect::<Vec<_>>().join(" "));
    }

    #[test]
    fn names_get_their_category() {
        let src = r#"
            namespace shop.cart
            const MAX: u64 = 3
            enum Status { Open, Paid { at: u64 } }
            pub fn Line.total<T: Copy>(l: Line) -> u64 { l.qty.min(MAX) }
            fn main() {
                std.sys.Stdio.write_out(greet())?
                let s = shop.cart.Status.Open
                let v = Vec.with_capacity<Map<str, u64>>(8)
                v.push(.Some(Line { qty: 1 }))
                let u = std.url"https://x/$id"
            }
        "#;
        assert_eq!(words(src, Highlight::Function), ["total", "main"]);
        assert_eq!(words(src, Highlight::FunctionCall), ["min", "write_out", "greet", "with_capacity", "push", "url"]);
        assert_eq!(words(src, Highlight::Constant), ["MAX", "Open", "Paid", "MAX", "Open", "Some"]);
        assert_eq!(
            words(src, Highlight::Type),
            ["Status", "Line", "T", "Copy", "Line", "Stdio", "Status", "Vec", "Map", "Line"]
        );
        assert_eq!(words(src, Highlight::Namespace), ["shop", "cart", "std", "sys", "shop", "cart", "std"]);
        assert_eq!(words(src, Highlight::Property), ["at", "qty", "qty"]);
        assert_eq!(words(src, Highlight::Builtin), ["u64", "u64", "u64", "str", "u64"]);
    }

    #[test]
    fn tokens_are_sorted_and_merged() {
        let src = "// hi\nfn f() { g({}) } // end\n/// doc";
        let out = highlights(src);
        assert!(out.windows(2).all(|w| w[0].range.end <= w[1].range.start));
        assert_eq!(out.first().unwrap().kind, Highlight::Comment);
        assert_eq!(out.last().unwrap().kind, Highlight::DocComment);
        assert!(out.iter().any(|t| &src[t.range.clone()] == "({})"));
    }
}
