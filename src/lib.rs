//! Blood for OpenIDEA. The manifest contributes the language, its server, icons
//! and run configurations; this code adds what needs to read the source:
//! highlighting, structure, folds, gutter buttons and the test tree.

pub mod highlight;
pub mod lexer;
pub mod outline;
pub mod test_output;

use openidea_plugin::language_features::{GutterAction, LanguageFeatures};
use openidea_plugin::providers::Document;
use openidea_plugin::syntax::{Fold, Symbol, SyntaxProvider, Token};
use openidea_plugin::{Error, Invocation, Plugin, PluginTestEvent, TestResults, host, register_plugin};
use outline::Runnable;

/// The `[[contributes.commands]]` id in plugin.toml.
const RUN_COMMAND: &str = "run";

#[derive(Default)]
pub struct Blood {
    tests: test_output::TestOutput,
}

impl Plugin for Blood {
    /// The gutter passes what to run; from Find Action it is what the caret is in.
    fn run_command(&mut self, id: &str, ctx: &Invocation, arg: Option<&str>) -> Result<Option<String>, Error> {
        if id != RUN_COMMAND {
            return Err(format!("unknown command {id}").into());
        }
        let mut parts = arg.unwrap_or_default().splitn(3, '\n');
        if let (Some(config), Some(path), Some(target)) = (parts.next(), parts.next(), parts.next()) {
            start(ctx, config, path, target)?;
        } else {
            let editor = ctx.editor().filter(|e| e.language() == "blood").ok_or("Open a Blood file first")?;
            let line = editor.selections()?.first().map_or(0, |s| s.start.line);
            let runnables = outline::outline(&editor.document()?.text).runnables;
            let found = runnables.into_iter().rfind(|r| r.line <= line);
            let found = found.ok_or("There is no test or main function above the caret")?;
            start(ctx, config_of(&found), &editor.path(), &found.target)?;
        }
        Ok(None)
    }
}

/// Runs `target` of the file at `path` as its own package would: the IDE has the configurations of plugin.toml
/// only for a package at the project root, and a plugin can't give it others for a folder below.
fn start(ctx: &Invocation, config: &str, path: &str, target: &str) -> Result<(), Error> {
    let project = ctx.project().ok_or("Open a project first")?;
    match package_of(path, |file| project.exists(file).unwrap_or(false)) {
        Some(folder) if folder == project.root()?.trim_end_matches('/') => {
            host::start_run(config, &[target.to_owned()], false).map(drop).map_err(explain)
        }
        Some(folder) => {
            let name = folder.rsplit('/').next().unwrap_or(folder);
            let why = "Blood runs a package from the project root. This one opens as a project in a new window.";
            if host::confirm(&format!("Open {name} as a project?"), why)? {
                host::open_project(folder, true)?;
            }
            Ok(())
        }
        // A script: `blood run` takes it by its path.
        None if config == "run" => {
            let title = path.rsplit('/').next().unwrap_or(path);
            host::open_terminal(title, "blood", &["run".to_owned(), path.to_owned()]).map_err(explain)
        }
        None => Err("There is no package.blood or workspace.blood above this file".into()),
    }
}

/// The folder Blood works from for the file at `path`: the outermost workspace, else the nearest package.
fn package_of(path: &str, exists: impl Fn(&str) -> bool) -> Option<&str> {
    let parent = |path| str::rsplit_once(path, '/').map(|(folder, _)| folder);
    let folders: Vec<&str> = std::iter::successors(parent(path), |folder| parent(folder)).collect();
    let having = |file: &str| folders.iter().map(|f| exists(&format!("{f}/{file}"))).collect::<Vec<_>>();
    let workspace = having("workspace.blood").iter().rposition(|&found| found);
    workspace.or_else(|| having("package.blood").iter().position(|&found| found)).map(|i| folders[i])
}

/// When `blood` is missing or not allowed the IDE only says it has no such configuration; starting it tells why.
fn explain(error: Error) -> Error {
    match host::run_process("blood", &["-V".to_owned()], None) {
        Err(Error::Denied(what)) if what == "process:blood" => {
            "Blood may not run yet: select process:blood in Settings › Plugins › Blood".into()
        }
        Err(why) => why,
        Ok(_) => error,
    }
}

/// The `[[contributes.runDetectors]]` id in plugin.toml.
fn config_of(r: &Runnable) -> &'static str {
    if r.test { "test" } else { "run" }
}

impl SyntaxProvider for Blood {
    fn highlights(&mut self, _language: &str, text: &str) -> Vec<Token> {
        highlight::highlights(text)
    }

    fn outline(&mut self, _language: &str, text: &str) -> Vec<Symbol> {
        outline::outline(text).symbols
    }

    fn folding(&mut self, _language: &str, text: &str) -> Vec<Fold> {
        outline::folds(text)
    }
}

impl LanguageFeatures for Blood {
    fn gutter_actions(&mut self, doc: &Document) -> Vec<GutterAction> {
        let action = |r: Runnable| GutterAction {
            line: r.line,
            icon: Some("run".into()),
            tooltip: format!("Run '{}'", r.target),
            command: RUN_COMMAND.into(),
            argument: Some(format!("{}\n{}\n{}", config_of(&r), doc.path, r.target)),
        };
        outline::outline(&doc.text).runnables.into_iter().map(action).collect()
    }
}

impl TestResults for Blood {
    fn parse(&mut self, _config: &str, chunk: &str) -> Vec<PluginTestEvent> {
        self.tests.push(chunk)
    }

    /// Rerun Failed Tests and Run on a row of the tree: `blood test` takes both suites and tests by name.
    fn select_tests(&mut self, _config: &str, tests: &[Vec<String>]) -> Option<Vec<String>> {
        let options = ["test", "--format=tty", "--no-color"].map(str::to_owned);
        Some(options.into_iter().chain(tests.iter().map(|path| path.join("."))).collect())
    }
}

register_plugin!(Blood, syntax, language_features, test_results);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gutter_runs_by_full_name() {
        let text = "namespace a\nfn main() { }\ntest \"x y\" { }".into();
        let doc = Document { path: "/p/a.blood".into(), text, ..Document::default() };
        let actions = Blood::default().gutter_actions(&doc);
        let rows: Vec<_> = actions.iter().map(|a| (a.line, a.argument.as_deref().unwrap())).collect();
        assert_eq!(rows, [(1, "run\n/p/a.blood\na.main"), (2, "test\n/p/a.blood\na.x y")]);
    }

    #[test]
    fn finds_the_folder_blood_works_from() {
        let of = |files: &'static [&str]| package_of("D:/w/lib/src/a.blood", |file| files.contains(&file));
        assert_eq!(of(&["D:/w/lib/package.blood", "D:/w/package.blood"]), Some("D:/w/lib"));
        assert_eq!(of(&["D:/w/lib/package.blood", "D:/w/workspace.blood"]), Some("D:/w"));
        assert_eq!(of(&[]), None);
    }

    /// `MockHost` has no run configurations, like the IDE while `blood` may not run.
    #[test]
    fn runs_what_the_project_can_run() {
        let mock = openidea_plugin::mock::MockHost::install().with_capabilities(&["editor.read", "project.read"]);
        mock.add_file("package.blood", "");
        mock.add_file("tools/shop/package.blood", "");
        let run = |arg: &str| Blood::default().run_command("run", &mock.invocation(), Some(arg));

        let why = run("test\n/project/a.blood\na.x y").unwrap_err().to_string();
        assert!(why.contains("select process:blood"), "{why}");
        run("test\n/project/tools/shop/a.blood\na.x y").unwrap();
        assert!(mock.opened_projects().is_empty(), "not confirmed");
        mock.answer_next_prompt(Some(&["ok"]));
        run("test\n/project/tools/shop/a.blood\na.x y").unwrap();
        assert_eq!(mock.opened_projects(), [("/project/tools/shop".to_owned(), true)]);
        assert!(run("test\n/scratches/a.blood\na.x").unwrap_err().to_string().contains("no package.blood"));
    }

    #[test]
    fn selects_tests_by_their_full_name() {
        let tests = [vec!["a.b".to_owned(), "x y".to_owned()], vec!["bare".to_owned()]];
        assert_eq!(
            Blood::default().select_tests("test", &tests).unwrap(),
            ["test", "--format=tty", "--no-color", "a.b.x y", "bare"]
        );
    }
}
