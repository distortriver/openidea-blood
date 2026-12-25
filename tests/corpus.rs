//! Checks every `.blood` file under `$BLOOD_CORPUS`, such as a clone of
//! anomalyco/blood: `BLOOD_CORPUS=../blood cargo test --release --test corpus -- --nocapture`

use openidea_plugin::syntax::Token;
use openidea_plugin_blood::lexer::{Kind, lex};
use openidea_plugin_blood::{highlight, outline};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn blood_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            blood_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "blood") {
            out.push(path);
        }
    }
}

fn check(src: &str) -> Result<(), String> {
    let toks = lex(src);
    let mut depth = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        let text = src.get(t.start..t.end).ok_or("a token cuts a character")?;
        if i > 0 && toks[i - 1].end > t.start {
            return Err(format!("overlap at {}", t.start));
        }
        match text {
            "(" | "[" | "{" if t.kind == Kind::Op => depth.push(text),
            ")" | "]" | "}" if t.kind == Kind::Op => {
                let open = depth.pop().unwrap_or("nothing");
                if !matches!((open, text), ("(", ")") | ("[", "]") | ("{", "}")) {
                    return Err(format!("{open} closed by {text} at byte {}", t.start));
                }
            }
            _ => {}
        }
    }
    if !depth.is_empty() {
        return Err(format!("{} brackets left open", depth.len()));
    }
    let gaps = toks.windows(2).map(|w| &src[w[0].end..w[1].start]);
    if let Some(gap) = gaps.into_iter().find(|g| !g.trim().is_empty()) {
        return Err(format!("not a token: {gap:?}"));
    }
    let tokens: Vec<Token> = highlight::highlights(src);
    if tokens.windows(2).any(|w| w[0].range.end > w[1].range.start) {
        return Err("highlights overlap".into());
    }
    let symbols = outline::outline(src).symbols;
    for (i, s) in symbols.iter().enumerate() {
        let inside = |p: usize| p < i && symbols[p].range.start <= s.range.start && s.range.end <= symbols[p].range.end;
        if s.name.is_empty() || s.range.start > s.name_range.start || s.name_range.end > s.range.end {
            return Err(format!("bad symbol {s:?}"));
        }
        if !s.parent.is_none_or(inside) {
            return Err(format!("{} is outside its parent", s.name));
        }
    }
    let lines = src.lines().count() as u32;
    if outline::folds(src).iter().any(|f| f.start_line >= f.end_line || f.end_line >= lines) {
        return Err("bad fold".into());
    }
    Ok(())
}

fn check_unfinished(src: &str) {
    assert!(highlight::highlights(src).iter().all(|t| src.get(t.range.clone()).is_some()));
    assert!(outline::outline(src).symbols.iter().all(|s| src.get(s.range.clone()).is_some()));
    outline::folds(src);
}

#[test]
fn corpus() {
    let Ok(dir) = std::env::var("BLOOD_CORPUS") else { return };
    let mut files = Vec::new();
    blood_files(Path::new(&dir), &mut files);
    let (mut failed, mut bytes, mut slowest) = (Vec::new(), 0, (Duration::ZERO, String::new()));
    for path in &files {
        let Ok(src) = std::fs::read_to_string(path) else { continue };
        bytes += src.len();
        let start = Instant::now();
        highlight::highlights(&src);
        slowest = slowest.max((start.elapsed(), format!("{} ({} KB)", path.display(), src.len() / 1024)));
        if let Err(why) = check(&src) {
            failed.push(format!("{}: {why}", path.display()));
        }
        // Code that is still being typed must not panic: cut the file short, and take a piece out.
        for part in 1..8 {
            let cut = src.ceil_char_boundary(src.len() * part / 8);
            check_unfinished(&src[..cut]);
            check_unfinished(&src[cut..]);
        }
    }
    println!("{} files, {} KB; slowest highlight {:?} {}", files.len(), bytes / 1024, slowest.0, slowest.1);
    assert!(!files.is_empty(), "no .blood files in {dir}");
    assert!(failed.is_empty(), "{} files failed:\n{}", failed.len(), failed.join("\n"));
}
