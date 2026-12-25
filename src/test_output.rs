//! Turns the text `blood test --format=tty` prints into the IDE's test tree:
//!
//! ```text
//! shop.cart_tests.adds a line (depth 0, Direct) native
//!   pass cases=1
//! shop.cart_tests.fails (depth 0, Direct) native
//!   fail cases=1: blood failure: assert failed in … (cart_tests.blood:7)
//! 3 != 4
//! refused shop.cart_tests.typo: [check] rejected …
//! listed=0 picked=3 …
//! ```

use openidea_plugin::{Location, PluginTestEvent, Position, Range, TestFailed, TestPassed, TestSkipped, TestStart};

#[derive(Default)]
pub struct TestOutput {
    /// A line that has not ended yet.
    pending: String,
    suites: Vec<String>,
    /// Tests printed without a verdict; a `refused` line may follow.
    open: Vec<String>,
    current: Option<String>,
    failure: Option<(String, Vec<String>)>,
}

impl TestOutput {
    pub fn push(&mut self, chunk: &str) -> Vec<PluginTestEvent> {
        self.pending.push_str(chunk);
        let mut events = Vec::new();
        while let Some(end) = self.pending.find('\n') {
            let line: String = self.pending.drain(..=end).collect();
            self.line(line.trim_end(), &mut events);
        }
        events
    }

    fn line(&mut self, line: &str, events: &mut Vec<PluginTestEvent>) {
        if line.starts_with("query-v2 test ") {
            *self = Self { pending: std::mem::take(&mut self.pending), ..Self::default() };
        } else if let Some(name) = header(line) {
            self.finish_failure(events);
            self.start(name, events);
        } else if let Some((name, why)) = line.strip_prefix("refused ").and_then(|l| self.split_name(l)) {
            self.finish_failure(events);
            self.fail_later(name, why);
        } else if let Some((name, why)) = line.strip_prefix("skipped ").and_then(|l| l.split_once(": ")) {
            self.finish_failure(events);
            self.start(name, events);
            self.settle(name);
            events.push(PluginTestEvent::Skipped(TestSkipped { id: name.into(), reason: Some(why.into()) }));
        } else if line.starts_with("listed=") || line.starts_with("ok listed=") {
            self.finish_failure(events);
        } else if let Some((name, (verdict, detail))) = self.current.clone().zip(verdict(line)) {
            self.settle(&name);
            match verdict {
                "pass" => events.push(PluginTestEvent::Passed(TestPassed { id: name, duration_ms: None })),
                "skip" => {
                    let reason = (!detail.is_empty()).then(|| detail.to_owned());
                    events.push(PluginTestEvent::Skipped(TestSkipped { id: name, reason }));
                }
                _ => self.fail_later(name, if detail.is_empty() { verdict } else { detail }),
            }
        } else if let Some((_, message)) = &mut self.failure {
            message.push(line.into());
        }
    }

    fn start(&mut self, name: &str, events: &mut Vec<PluginTestEvent>) {
        let (suite, test) = split_suite(name);
        if !suite.is_empty() && !self.suites.iter().any(|s| s == suite) {
            self.suites.push(suite.into());
            events.push(PluginTestEvent::SuiteStarted(TestStart {
                id: suite.into(),
                parent: None,
                name: suite.into(),
                location: None,
            }));
        }
        let parent = (!suite.is_empty()).then(|| suite.to_owned());
        events.push(PluginTestEvent::TestStarted(TestStart {
            id: name.into(),
            parent,
            name: test.into(),
            location: None,
        }));
        self.open.push(name.into());
        self.current = Some(name.into());
    }

    fn settle(&mut self, name: &str) {
        self.open.retain(|n| n != name);
        self.current = None;
    }

    /// The message may go on for several lines, so the event waits for the end of them.
    fn fail_later(&mut self, name: String, first_line: &str) {
        self.settle(&name);
        self.failure = Some((name, vec![first_line.into()]));
    }

    fn finish_failure(&mut self, events: &mut Vec<PluginTestEvent>) {
        let Some((id, message)) = self.failure.take() else { return };
        events.push(PluginTestEvent::Failed(TestFailed {
            id,
            duration_ms: None,
            location: message.iter().find_map(|line| source_of(line)),
            message: message.join("\n").trim_end().into(),
            expected: None,
            actual: None,
        }));
    }

    /// `NAME: why`, where the name of a test may have a colon too.
    fn split_name<'l>(&self, text: &'l str) -> Option<(String, &'l str)> {
        let name = self.open.iter().filter(|n| text.starts_with(&format!("{n}: "))).max_by_key(|n| n.len())?;
        Some((name.clone(), &text[name.len() + 2..]))
    }
}

/// `NAME (depth 0, Direct) native`
fn header(line: &str) -> Option<&str> {
    let (name, rest) = line.rsplit_once(" (depth ")?;
    let (inside, engine) = rest.split_once(") ")?;
    let (depth, reason) = inside.split_once(", ")?;
    let words =
        [reason, engine].iter().all(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
    (depth.parse::<u32>().is_ok() && words).then_some(name)
}

/// `  fail cases=1: detail`
fn verdict(line: &str) -> Option<(&str, &str)> {
    let (verdict, rest) = line.strip_prefix("  ")?.split_once(" cases=")?;
    let known = ["pass", "skip", "fail", "timeout", "crash", "gap", "drift"].contains(&verdict);
    known.then(|| (verdict, rest.split_once(": ").map_or("", |(_, detail)| detail)))
}

/// The place in `… (cart_tests.blood:7)` or ` --> cart_tests.blood:3:30`, relative to the project.
fn source_of(line: &str) -> Option<Location> {
    let end = line.find(".blood:")? + ".blood".len();
    let start = line[..end].rfind([' ', '(']).map_or(0, |i| i + 1);
    let mut numbers = line[end + 1..].split(|c: char| !c.is_ascii_digit()).map(|n| n.parse::<u32>().ok());
    let row = numbers.next()??.checked_sub(1)?;
    let path = &line[start..end];
    // The IDE drops a whole batch of results if one of them points outside the project.
    if path.starts_with('/') || path.contains([':', '\\']) || path.split('/').any(|p| p == "..") {
        return None;
    }
    let at = Position { line: row, character: 0 };
    Some(Location { path: path.into(), range: Range { start: at, end: at } })
}

/// `shop.cart_tests.parses 1.5` → `shop.cart_tests` and `parses 1.5`.
pub fn split_suite(name: &str) -> (&str, &str) {
    let mut at = 0;
    for part in name.split_inclusive('.') {
        let Some(word) = part.strip_suffix('.') else { break };
        if word.is_empty() || !word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            break;
        }
        // A name such as `1.5 is parsed` starts with a digit, a namespace never does.
        if word.as_bytes()[0].is_ascii_digit() {
            break;
        }
        at += part.len();
    }
    if at == 0 { ("", name) } else { (&name[..at - 1], &name[at..]) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Printed by Blood 0.0.22.
    const OUT: &str = include_str!("../tests/fixtures/blood-test.txt");

    fn row(e: &PluginTestEvent) -> String {
        match e {
            PluginTestEvent::SuiteStarted(s) => format!("suite {}", s.name),
            PluginTestEvent::TestStarted(t) => format!("start {} in {}", t.name, t.parent.as_deref().unwrap_or("-")),
            PluginTestEvent::Passed(t) => format!("pass {}", t.id),
            PluginTestEvent::Failed(t) => {
                let at = t.location.as_ref().map(|l| format!("{}:{}", l.path, l.range.start.line + 1));
                format!("fail {} at {}: {}", t.id, at.unwrap_or_default(), t.message.lines().nth(1).unwrap_or_default())
            }
            PluginTestEvent::Skipped(t) => format!("skip {}", t.id),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn reads_a_run_in_any_chunks() {
        let expected = [
            "suite app",
            "start greets in app",
            "pass app.greets",
            "suite app_tests",
            "start adds numbers in app_tests",
            "start fails on purpose in app_tests",
            "fail app_tests.fails on purpose at extra_tests.blood:7: 3 != 4",
            "fail app_tests.adds numbers at extra_tests.blood:3:  --> extra_tests.blood:3:30",
        ];
        for size in [1, 7, OUT.len()] {
            let mut parser = TestOutput::default();
            let events: Vec<_> =
                OUT.as_bytes().chunks(size).flat_map(|c| parser.push(std::str::from_utf8(c).unwrap())).collect();
            assert_eq!(events.iter().map(row).collect::<Vec<_>>(), expected, "chunks of {size}");
        }
    }

    #[test]
    fn sources() {
        let at = |line| source_of(line).map(|l| (l.path, l.range.start.line));
        assert_eq!(at("failed in app:x#1a (sub/a.blood:5)"), Some(("sub/a.blood".into(), 4)));
        assert_eq!(at(" --> a.blood:3:30"), Some(("a.blood".into(), 2)));
        for outside in ["(C:/x/a.blood:5)", "(/x/a.blood:5)", "(../a.blood:5)", "a.blood: no line", "a.blood:0"] {
            assert_eq!(at(outside), None, "{outside}");
        }
    }

    #[test]
    fn suites() {
        assert_eq!(split_suite("a.b_tests.parses 1.5"), ("a.b_tests", "parses 1.5"));
        assert_eq!(split_suite("a.1.5 is parsed"), ("a", "1.5 is parsed"));
        assert_eq!(split_suite("no namespace"), ("", "no namespace"));
    }

    #[test]
    fn colons_in_names() {
        let out = "a.x: y (depth 0, Direct) unprepared\nrefused a.x: y: why\nlisted=0 picked=1\n";
        let events = TestOutput::default().push(out);
        assert!(
            matches!(&events[2], PluginTestEvent::Failed(f) if f.id == "a.x: y" && f.message == "why"),
            "{events:?}"
        );
    }
}
