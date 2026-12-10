//! `vexart new <name>`: write a project from the app template.
//!
//! The template is the one in `native/vexart-rs/examples/template_app`, embedded at build time, so
//! the example directory stays the only copy. Two placeholders are substituted: `{{name}}` (the
//! package name) and `{{vexart_rs}}` (the dependency line, which depends on where `vexart-rs`
//! comes from: it is not on crates.io, so a checkout path or a git URL).

use std::fs;
use std::path::{Path, PathBuf};

const CARGO_TOML: &str = include_str!("../../vexart-rs/examples/template_app/Cargo.toml.tmpl");
const MAIN_RS: &str = include_str!("../../vexart-rs/examples/template_app/main.rs.tmpl");
const README: &str = include_str!("../../vexart-rs/examples/template_app/README.md.tmpl");
const GITIGNORE: &str = "/target\n";
const FEATURES: &str = "features = [\"styled\", \"framework\"]";
const REPOSITORY: &str = "https://github.com/commonriskpro/Vexart";

pub const USAGE: &str = "\
Usage: vexart new <name> [--path <checkout> | --git <url> [--branch <name>] | --version <req>]

Create the project <name> (a directory, created here) from the app template: a Cargo package with
`src/main.rs` (two routes inside a shared layout, the themed components, and one headless test, so
`cargo test` passes from the start), a README with the dev commands, and a `.gitignore`.

Where `vexart-rs` comes from (it is not on crates.io yet):
  --path <dir>      a checkout of the Vexart repository (or its native/vexart-rs directory)
  --git <url>       a git repository, with --branch <name> to pick a branch
  --version <req>   a crates.io version requirement, for when the crate is published
  (none)            the checkout this `vexart` was built from, else the public repository

Switching later is one line of the generated Cargo.toml, shown there in a comment.
";

/// Where the generated project gets `vexart-rs` from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Path(PathBuf),
    Git { url: String, branch: Option<String> },
    Registry(String),
}

pub fn run(args: &[String]) -> i32 {
    match parse(args).and_then(|(target, source)| create(&target, source.as_ref())) {
        Ok(dir) => {
            let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            println!("Created {name}/ ({})", dir.display());
            println!("\n  cd {name}\n  cargo run --release        # or `vexart dev` to rebuild and restart on save");
            0
        }
        Err(message) => {
            eprintln!("vexart new: {message}\n\n{USAGE}");
            2
        }
    }
}

fn parse(args: &[String]) -> Result<(PathBuf, Option<Source>), String> {
    let mut target = None;
    let (mut path, mut git, mut branch, mut version) = (None, None, None, None);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_owned())),
            _ => (arg.as_str(), None),
        };
        let mut value = |what: &str| inline.clone().or_else(|| it.next().cloned()).ok_or(format!("{flag} needs {what}"));
        match flag {
            "--path" => path = Some(value("a directory")?),
            "--git" => git = Some(value("a URL")?),
            "--branch" => branch = Some(value("a branch name")?),
            "--version" => version = Some(value("a version requirement")?),
            f if f.starts_with('-') => return Err(format!("unknown option {f}")),
            _ if target.is_none() => target = Some(PathBuf::from(arg)),
            _ => return Err(format!("unexpected argument {arg}")),
        }
    }
    let target = target.ok_or("missing the project name")?;
    if branch.is_some() && git.is_none() {
        return Err("--branch needs --git".into());
    }
    let source = match (path, git, version) {
        (None, None, None) => None,
        (Some(p), None, None) => Some(Source::Path(vexart_rs_dir(Path::new(&p))?)),
        (None, Some(url), None) => Some(Source::Git { url, branch }),
        (None, None, Some(req)) => Some(Source::Registry(req)),
        _ => return Err("--path, --git and --version are alternatives: give one".into()),
    };
    Ok((target, source))
}

/// The `native/vexart-rs` directory inside `dir`, or `dir` itself when it is that crate.
fn vexart_rs_dir(dir: &Path) -> Result<PathBuf, String> {
    let is_crate = |d: &Path| fs::read_to_string(d.join("Cargo.toml")).is_ok_and(|t| t.contains("name = \"vexart-rs\""));
    [dir.to_path_buf(), dir.join("native/vexart-rs")]
        .into_iter()
        .find(|d| is_crate(d))
        .and_then(|d| fs::canonicalize(d).ok())
        .ok_or_else(|| format!("{} is neither the vexart-rs crate nor a checkout containing native/vexart-rs", dir.display()))
}

/// A valid, non-clashing package name (what `cargo new` enforces, plus the crate it depends on).
pub fn check_name(name: &str) -> Result<(), String> {
    let mut chars = name.chars();
    let first = chars.next().ok_or("the project name is empty")?;
    if !first.is_ascii_alphabetic() {
        return Err(format!("`{name}` must start with a letter"));
    }
    if let Some(bad) = name.chars().find(|c| !(c.is_ascii_alphanumeric() || *c == '-' || *c == '_')) {
        return Err(format!("`{name}` contains `{bad}`: use letters, digits, `-` and `_`"));
    }
    let normal = name.replace('-', "_").to_ascii_lowercase();
    if ["vexart_rs", "vexart_core", "std", "core", "alloc", "test", "proc_macro"].contains(&normal.as_str()) {
        return Err(format!("`{name}` would clash with a crate the project depends on; pick another name"));
    }
    Ok(())
}

fn toml_string(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

/// The `[dependencies]` line(s) for `vexart-rs`.
pub fn dependency(source: &Source) -> String {
    let registry = format!("vexart-rs = {{ version = \"{}\", {FEATURES} }}", env!("CARGO_PKG_VERSION"));
    let switch = format!("# vexart-rs is not on crates.io yet. Once it is, replace the line below with:\n#   {registry}\n");
    match source {
        Source::Path(path) => format!("{switch}vexart-rs = {{ path = \"{}\", {FEATURES} }}", toml_string(&path.to_string_lossy())),
        Source::Git { url, branch } => {
            let branch = branch.as_ref().map(|b| format!(", branch = \"{}\"", toml_string(b))).unwrap_or_default();
            format!("{switch}vexart-rs = {{ git = \"{}\"{branch}, {FEATURES} }}", toml_string(url))
        }
        Source::Registry(req) => format!("vexart-rs = {{ version = \"{}\", {FEATURES} }}", toml_string(req)),
    }
}

/// The source used when none is given: the checkout this binary was built from, if it is still
/// there, else the public repository.
fn default_source() -> Source {
    let built_from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../vexart-rs");
    match vexart_rs_dir(&built_from) {
        Ok(path) => Source::Path(path),
        Err(_) => Source::Git { url: REPOSITORY.into(), branch: None },
    }
}

pub fn render(template: &str, name: &str, dependency: &str) -> String {
    template.replace("{{name}}", name).replace("{{vexart_rs}}", dependency)
}

/// Write the project at `target` (the last path component is the package name).
pub fn create(target: &Path, source: Option<&Source>) -> Result<PathBuf, String> {
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or("the project name is empty")?;
    check_name(&name)?;
    if target.exists() && fs::read_dir(target).map_err(|e| e.to_string())?.next().is_some() {
        return Err(format!("{} already exists and is not empty", target.display()));
    }
    let dependency = dependency(&source.cloned().unwrap_or_else(default_source));
    let write = |relative: &str, text: String| -> Result<(), String> {
        let file = target.join(relative);
        fs::create_dir_all(file.parent().unwrap_or(target)).map_err(|e| format!("{}: {e}", file.display()))?;
        fs::write(&file, text).map_err(|e| format!("{}: {e}", file.display()))
    };
    write("Cargo.toml", render(CARGO_TOML, &name, &dependency))?;
    write("src/main.rs", render(MAIN_RS, &name, &dependency))?;
    write("README.md", render(README, &name, &dependency))?;
    write(".gitignore", GITIGNORE.into())?;
    fs::canonicalize(target).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_cargo_rules_and_avoid_the_dependency() {
        assert!(check_name("my-app").is_ok() && check_name("app_2").is_ok());
        for bad in ["", "1app", "my app", "my.app", "vexart-rs", "Vexart_Core", "test"] {
            assert!(check_name(bad).is_err(), "{bad:?} should be refused");
        }
    }

    #[test]
    fn the_dependency_line_names_its_source_and_the_way_back_to_crates_io() {
        let path = dependency(&Source::Path(PathBuf::from("/x/native/vexart-rs")));
        assert!(path.contains("vexart-rs = { path = \"/x/native/vexart-rs\", features = [\"styled\", \"framework\"] }"));
        assert!(path.contains("#   vexart-rs = { version = \"0.1.0\""), "the crates.io form is in a comment: {path}");
        let git = dependency(&Source::Git { url: "https://h/r".into(), branch: Some("dev".into()) });
        assert!(git.contains("git = \"https://h/r\", branch = \"dev\""));
        let registry = dependency(&Source::Registry("0.2".into()));
        assert_eq!(registry, "vexart-rs = { version = \"0.2\", features = [\"styled\", \"framework\"] }");
        assert!(dependency(&Source::Path(PathBuf::from("C:\\a\"b"))).contains("path = \"C:\\\\a\\\"b\""), "TOML escaping");
    }

    #[test]
    fn arguments_choose_exactly_one_source() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(parse(&args(&[])).is_err());
        assert!(parse(&args(&["a", "b"])).is_err());
        assert!(parse(&args(&["a", "--git", "u", "--version", "1"])).is_err());
        assert!(parse(&args(&["a", "--branch", "b"])).is_err());
        let (target, source) = parse(&args(&["a", "--git=u", "--branch", "b"])).unwrap();
        assert_eq!(target, PathBuf::from("a"));
        assert_eq!(source, Some(Source::Git { url: "u".into(), branch: Some("b".into()) }));
    }

    #[test]
    fn the_template_is_filled_in() {
        let text = render(CARGO_TOML, "demo", "vexart-rs = \"x\"");
        assert!(text.contains("name = \"demo\"") && text.contains("vexart-rs = \"x\"") && !text.contains("{{"));
        assert!(render(MAIN_RS, "demo", "").contains("AppOptions::new(\"demo\")"));
    }
}
