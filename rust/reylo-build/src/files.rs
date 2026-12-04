//! The `.sql` files a command names: a file, a directory searched for `.sql` files, or a glob in
//! quotes, which Reylo expands itself so that `'src/**/*.sql'` reads the same in every shell.
//! `reylo analyze` and `reylo generate` read their paths with it, and `reylo generate typescript`
//! reads them the same way (src/generate.ts): both are held to file-cases.json.

use std::path::{Component, Path, PathBuf};

/// The directories a directory's search leaves out: dependencies and build output.
const SKIPPED: &[&str] = &["node_modules", "dist", "build", "out", "target", "coverage"];

/// The `.sql` files a path names, and those a directory's search left out because git ignores them,
/// which a message saying none was found names.
#[derive(Debug, Default)]
pub struct Found {
    pub files: Vec<PathBuf>,
    pub ignored: Vec<PathBuf>,
}

/// The `.sql` files `path` names, from `cwd`, sorted: the file itself, every `.sql` file under a
/// directory (leaving out [`SKIPPED`], hidden directories and what git ignores below it), or what a
/// glob matches, each directory it matches searched the same way. A path that exists is itself,
/// whatever characters it holds, as a directory named `[slug]` is.
pub fn sql_files(path: &str, cwd: &Path) -> Result<Found, String> {
    let mut found = Found::default();
    let full = normal(&cwd.join(path));
    if full.is_dir() {
        search(&full, &mut found);
    } else if full.exists() {
        found.files.push(full);
    } else if is_glob(path) {
        let root = normal(&cwd.join(glob_root(path)));
        let rest = path[glob_root(path).len()..].trim_start_matches(std::path::is_separator);
        // The root is the working directory's path and what the glob names before its first
        // wildcard, neither of which is the glob's: a `[` in either is a character. The crate
        // still finds an escaped component by listing its parent, with the match's options.
        let escaped = glob::Pattern::escape(&root.to_string_lossy());
        let joint = if escaped.ends_with(std::path::is_separator) { "" } else { std::path::MAIN_SEPARATOR_STR };
        // As a directory's search reads `.SQL` too, on every system.
        let options = glob::MatchOptions { case_sensitive: false, require_literal_leading_dot: true, ..Default::default() };
        let matches = glob::glob_with(&format!("{escaped}{joint}{rest}"), options).map_err(|e| format!("{path} is not a glob Reylo reads: {}", e.msg))?;
        // A wildcard passes over what a directory's search leaves out, as `**` would otherwise
        // reach into `target/`, and over `.` and `..`, which a component that starts with a dot
        // matches.
        // Read as text, since a path's components drop a `.` that ends it.
        let root_text = root.to_string_lossy().into_owned();
        // A link to a directory is passed over, as a directory's search passes over one, so that a
        // directory reached by a link too is read once.
        let linked = |entry: &Path| entry.ancestors().take_while(|at| at.starts_with(&root) && *at != root.as_path()).any(|at| at.is_symlink() && at.is_dir());
        let left_out = |entry: &Path| {
            let text = entry.to_string_lossy();
            text.strip_prefix(root_text.as_str()).is_some_and(|rest| rest.split(std::path::is_separator).any(|part| part == "." || part == ".." || SKIPPED.contains(&part))) || linked(entry)
        };
        for entry in matches.flatten().filter(|entry| !left_out(entry)) {
            if entry.is_dir() {
                search(&entry, &mut found);
            } else if is_sql(&entry) {
                found.files.push(entry);
            }
        }
    } else {
        return Err(format!("{path} does not exist"));
    }
    sorted(&mut found.files);
    sorted(&mut found.ignored);
    Ok(found)
}

/// Every `.sql` file the paths `inputs` name, from `cwd`, sorted, as `reylo generate` reads them;
/// or why there are none: each path that cannot be read, or [`none_found`].
pub fn gather(inputs: &[String], cwd: &Path) -> Result<Vec<PathBuf>, Vec<String>> {
    let mut found = Found::default();
    let mut errors = Vec::new();
    for input in inputs {
        match sql_files(input, cwd) {
            Ok(more) => {
                found.files.extend(more.files);
                found.ignored.extend(more.ignored);
            }
            Err(message) => errors.push(message),
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    sorted(&mut found.files);
    if found.files.is_empty() {
        return Err(vec![none_found(inputs, &found.ignored, cwd)]);
    }
    Ok(found.files)
}

/// The message for paths that name no `.sql` file, which names the files git ignores among those
/// found, since the files exist and naming one reads it.
pub fn none_found(inputs: &[String], ignored: &[PathBuf], cwd: &Path) -> String {
    let under = format!("no .sql file under {}", inputs.join(", "));
    let mut ignored = ignored.to_vec();
    sorted(&mut ignored);
    if ignored.is_empty() {
        return under;
    }
    let mut listed: Vec<String> = ignored.iter().take(5).map(|file| shown(cwd, file)).collect();
    if ignored.len() > 5 {
        let last = listed.pop().unwrap_or_default();
        listed.push(format!("{last} and {} more", ignored.len() - 5));
    }
    format!("{under}: git ignores every one found ({}); name a file to read it", listed.join(", "))
}

/// Sorts `paths` by their text, as the TypeScript generator sorts its strings, and drops repeats.
fn sorted(paths: &mut Vec<PathBuf>) {
    paths.sort_by(|a, b| a.as_os_str().cmp(b.as_os_str()));
    paths.dedup();
}

/// `path` with its `.` components dropped and each `..` taking the component before it, by its text
/// alone, as Node's `path.resolve` reads a path, so that one file reached two ways is one file.
fn normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(component);
                }
            }
            _ => out.push(component),
        }
    }
    out
}

/// A path from `cwd`, written with `/` on every system, with `..` for each directory up from `cwd`.
fn shown(cwd: &Path, path: &Path) -> String {
    let (cwd, path) = (normal(cwd), normal(path));
    let (from, to): (Vec<Component>, Vec<Component>) = (cwd.components().collect(), path.components().collect());
    let shared = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    if shared == 0 {
        return path.to_string_lossy().replace('\\', "/");
    }
    let up = std::iter::repeat_n("..".to_string(), from.len() - shared);
    let down = to[shared..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned());
    let parts: Vec<String> = up.chain(down).collect();
    if parts.is_empty() { ".".into() } else { parts.join("/") }
}

/// Whether `path` holds a glob's wildcard, which a shell left unexpanded because it was quoted.
pub fn is_glob(path: &str) -> bool {
    path.contains(['*', '?', '['])
}

/// The directory a glob's matches are all under: its path up to the first wildcard, with the
/// separator that ends it where that is a root, as `/` and `C:\` are.
pub fn glob_root(path: &str) -> &str {
    let wildcard = path.find(['*', '?', '[']).unwrap_or(path.len());
    let Some(slash) = path[..wildcard].rfind(std::path::is_separator) else { return "" };
    let before = &path[..slash];
    let drive = before.len() == 2 && before.as_bytes()[0].is_ascii_alphabetic() && before.as_bytes()[1] == b':';
    if before.is_empty() || (drive && cfg!(windows)) { &path[..slash + 1] } else { before }
}

fn is_sql(path: &Path) -> bool {
    path.extension().is_some_and(|x| x.eq_ignore_ascii_case("sql"))
}

/// Every `.sql` file under `dir` that git does not ignore, into `found`, and those it does into
/// `found.ignored`. Where git ignores `dir` itself it ignores everything under it, so a directory a
/// command names is read whole, as a file it names is. A repository inside it, a submodule or a
/// clone, is searched by its own rules, since git answers for no path inside a submodule.
fn search(dir: &Path, found: &mut Found) {
    let (mut files, mut nested) = (Vec::new(), Vec::new());
    walk(dir, &mut files, &mut nested);
    let asked: Vec<PathBuf> = files.iter().chain(&nested).cloned().collect();
    let mut ignored: std::collections::HashSet<PathBuf> = git_ignored(dir, &asked, false).into_iter().collect();
    // Git ignores a directory that holds a tracked file only without its index.
    if !ignored.is_empty() && !git_ignored(dir, &[dir.to_path_buf()], true).is_empty() {
        ignored.clear();
    }
    for file in files {
        if ignored.contains(&file) { found.ignored.push(file) } else { found.files.push(file) }
    }
    for repository in nested {
        if ignored.contains(&repository) {
            found.ignored.extend(every_file(&repository));
        } else {
            search(&repository, found);
        }
    }
}

/// Every `.sql` file under `dir`, the repositories inside it included, as [`walk`] reads one.
fn every_file(dir: &Path) -> Vec<PathBuf> {
    let (mut files, mut nested) = (Vec::new(), Vec::new());
    walk(dir, &mut files, &mut nested);
    for repository in nested {
        files.extend(every_file(&repository));
    }
    files
}

/// Every `.sql` file under `dir` into `out`, leaving out the directories [`SKIPPED`] names and hidden
/// ones but `.server`, whose queries a framework keeps there; and each directory below it that is a
/// repository of its own into `nested`, unread.
fn walk(dir: &Path, out: &mut Vec<PathBuf>, nested: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            if SKIPPED.contains(&name.as_str()) || (name.starts_with('.') && name != ".server") {
                continue;
            }
            if path.join(".git").exists() {
                nested.push(path);
            } else {
                walk(&path, out, nested);
            }
        } else if kind.is_file() && is_sql(&path) {
            out.push(path);
        }
    }
}

/// The paths among `paths` that git ignores, by its index too unless `no_index`: none where git is
/// missing, `dir` is in no repository, or git fails.
fn git_ignored(dir: &Path, paths: &[PathBuf], no_index: bool) -> Vec<PathBuf> {
    use std::io::Write;
    if paths.is_empty() {
        return Vec::new();
    }
    let Ok(mut child) = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["check-ignore", "--stdin", "-z"])
        .args(no_index.then_some("--no-index"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return Vec::new();
    };
    let list: Vec<u8> = paths.iter().flat_map(|f| f.to_string_lossy().into_owned().into_bytes().into_iter().chain([0])).collect();
    // The list is written while git's answer is read: git writes each ignored path as it reads it,
    // and stops reading once a full pipe stops its writes.
    let writer = child.stdin.take().map(|mut stdin| std::thread::spawn(move || drop(stdin.write_all(&list))));
    let Ok(out) = child.wait_with_output() else { return Vec::new() };
    if let Some(writer) = writer {
        let _ = writer.join();
    }
    // 0: some are ignored; 1: none is; anything else: what it wrote before it failed is no answer.
    if out.status.code() != Some(0) {
        return Vec::new();
    }
    // Git writes each path as it was given, but with `/` for `\` on Windows, where it is a separator.
    let slashed = |s: &str| if cfg!(windows) { s.replace('\\', "/") } else { s.to_string() };
    let answered: std::collections::HashSet<String> = out.stdout.split(|b| *b == 0).filter(|s| !s.is_empty()).map(|s| slashed(&String::from_utf8_lossy(s))).collect();
    paths.iter().filter(|f| answered.contains(&slashed(&f.to_string_lossy()))).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("reylo-files-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&dir);
        for file in ["src/a.sql", "src/users/get.sql", "src/users/notes.md", "src/posts/list.SQL", "src/target/skip.sql", "src/.hidden/skip.sql", "other/x.sql"] {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "select 1").unwrap();
        }
        dir
    }

    fn names(dir: &Path, files: Vec<PathBuf>) -> Vec<String> {
        files.iter().map(|f| f.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/")).collect()
    }

    #[test]
    fn a_directory_is_searched_leaving_out_build_output_and_hidden_ones() {
        let dir = tree();
        assert_eq!(names(&dir, sql_files("src", &dir).unwrap().files), ["src/a.sql", "src/posts/list.SQL", "src/users/get.sql"]);
    }

    #[test]
    fn a_glob_is_expanded_and_the_directories_it_matches_searched() {
        let dir = tree();
        assert_eq!(names(&dir, sql_files("src/**/*.sql", &dir).unwrap().files), ["src/a.sql", "src/posts/list.SQL", "src/users/get.sql"]);
        assert_eq!(names(&dir, sql_files("src/u*", &dir).unwrap().files), ["src/users/get.sql"]);
    }

    #[test]
    fn a_file_is_itself_and_a_missing_path_is_refused() {
        let dir = tree();
        assert_eq!(names(&dir, sql_files("other/x.sql", &dir).unwrap().files), ["other/x.sql"]);
        assert_eq!(sql_files("nowhere", &dir).unwrap_err(), "nowhere does not exist");
    }

    /// Every case of file-cases.json, which `reylo generate typescript` is held to as well
    /// (tests/generate.test.ts): the files the paths name, or the messages that say why there are none.
    #[test]
    fn the_paths_read_as_file_cases_says() {
        let table: serde_json::Value = serde_json::from_str(include_str!("file-cases.json")).unwrap();
        // A `[` in the directory the paths are read from is a character, never a glob's.
        let dir = std::env::temp_dir().join(format!("reylo-file-cases-[x]-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for file in table["tree"].as_array().unwrap() {
            let path = dir.join(file.as_str().unwrap());
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "select 1").unwrap();
        }
        let git = |at: &Path, args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(at).args(args).status().unwrap().success(), "git {args:?}");
        let strings = |v: &serde_json::Value| v.as_array().unwrap().iter().map(|s| s.as_str().unwrap().to_string()).collect::<Vec<_>>();
        // Each repository with no excludes but its own, whatever the machine's git configuration says.
        let repositories = std::iter::once(String::new()).chain(strings(&table["repositories"]));
        for repository in repositories {
            let at = dir.join(&repository);
            git(&at, &["init", "-q"]);
            git(&at, &["config", "core.excludesFile", &dir.join("no-excludes").to_string_lossy()]);
        }
        for (link, target) in table["links"].as_object().unwrap() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(target.as_str().unwrap(), dir.join(link)).unwrap();
            // A junction on Windows, which needs no privilege and reads as a link.
            #[cfg(windows)]
            assert!(std::process::Command::new("cmd").arg("/C").arg("mklink").arg("/J").arg(dir.join(link)).arg(dir.join(link).parent().unwrap().join(target.as_str().unwrap())).status().unwrap().success());
        }
        for (at, text) in table["gitignore"].as_object().unwrap() {
            std::fs::write(dir.join(at).join(".gitignore"), text.as_str().unwrap()).unwrap();
        }
        for file in strings(&table["tracked"]) {
            git(&dir, &["add", "-f", &file]);
        }
        for submodule in strings(&table["submodules"]) {
            git(&dir, &["update-index", "--add", "--cacheinfo", &format!("160000,{},{submodule}", "1".repeat(40))]);
        }
        for case in table["cases"].as_array().unwrap() {
            let paths = strings(&case["paths"]);
            let got = match gather(&paths, &dir) {
                Ok(files) => serde_json::json!({ "files": names(&dir, files) }),
                Err(errors) => serde_json::json!({ "error": errors }),
            };
            let want = if case.get("files").is_some() { serde_json::json!({ "files": case["files"] }) } else { serde_json::json!({ "error": case["error"] }) };
            assert_eq!(got, want, "{}", case["case"]);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_globs_root_is_its_path_up_to_the_wildcard() {
        assert_eq!(glob_root("src/**/*.sql"), "src");
        assert_eq!(glob_root("src/queries/*.sql"), "src/queries");
        assert_eq!(glob_root("*.sql"), "");
    }
}
