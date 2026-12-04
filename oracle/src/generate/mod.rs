//! Statements drawn at random, run through the oracle's own checks, and shrunk where they fail.
//!
//! The cases of `oracle/cases/` are written by hand, so they check the combinations someone
//! thought of. Here a seed draws each case instead: a small schema of a dialect, and statements
//! over it that combine joins, aggregates, set operations, subqueries, window functions, JSON
//! constructors and writes in ways nobody wrote (`sql.rs`). Each case runs as a case of
//! `oracle/cases/` runs, through its dialect's analysis, the same check under other session
//! settings, the format's rules, and the seeded runs that hold every value and row count to what
//! the engine inferred. A statement the database refuses is dropped, and one the engine cannot
//! analyze is counted apart: neither is a failure. Anything the checks report is.
//!
//! A failure is shrunk: its schema's and its statement's tapes ([`draw::Draw`]) are cut and made
//! smaller while the case still fails with a problem of the same kind, and what is left is written
//! as a case directory in `oracle/cases/`'s layout, ready to go into a pull request with the fix.
//! Every failure is printed with the seed and case number that draw it again.
//!
//!   reylo-oracle --generate postgres --url … --seed 7 --cases 200
//!   reylo-oracle --generate mysql --mysql-url … --seed 7 --case 31        # case 31 of seed 7 alone
//!   reylo-oracle --generate sqlite --cases 500 --out oracle/generated
//!   reylo-oracle --generate libsql                                       # SQLite's statements on libSQL
//!   reylo-oracle --generate clickhouse --clickhouse-url …
//!   reylo-oracle --sweep postgres --url …                                # the NULL sweep (`sweep.rs`)
//!
//! `--statements` sets how many statements each case draws (20), `--shrinks` how many candidates a
//! failure's shrinking may run (400), `--timeout` the milliseconds each run may take (2000), and
//! `--out` where the shrunk cases go (`oracle/generated`).

mod draw;
mod sql;
mod sweep;

use crate::seed;
use draw::{candidates, mix, Draw};
use serde_json::Value;
use sql::{Dialect, Gen};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// What one generated case's checks found.
#[derive(Default)]
pub(crate) struct Checked {
    /// The statements the database took and the engine analyzed: what the checks ran.
    pub analyzed: Vec<(String, String, Value)>,
    /// The statements the database refused, each with its error.
    pub refused: Vec<(String, String)>,
    /// The statements the engine could not analyze, each with its text and the engine's error.
    pub failed: Vec<(String, String, String)>,
    /// What the checks found, each line starting with its statement's file.
    pub problems: Vec<String>,
    /// The statements that never ran, each with its first error.
    pub unchecked: Vec<(String, String)>,
    /// The statements that ran only on empty tables, every run on a seeded state failing: each
    /// with its first error.
    pub empty_only: Vec<(String, String)>,
}

impl Checked {
    /// One statement's analysis, kept for the checks unless the database refused it.
    pub(crate) fn add(&mut self, file: &str, sql: &str, analysis: Result<Value, String>) {
        match analysis {
            Ok(a) => match refusal(&a) {
                Some(why) => self.refused.push((file.to_string(), why)),
                None => self.analyzed.push((file.to_string(), sql.to_string(), a)),
            },
            // A statement the database took and the engine cannot analyze is a failure of its own.
            Err(e) => {
                self.problems.push(format!("{file}: the engine could not analyze it: {}", e.split_whitespace().collect::<Vec<_>>().join(" ")));
                self.failed.push((file.to_string(), sql.to_string(), e));
            }
        }
    }

    /// The seeding's report, and the format's rules held to every analysis.
    pub(crate) fn absorb(&mut self, report: seed::Report) {
        for (file, _, analysis) in &self.analyzed {
            for v in crate::validity::violations(analysis) {
                self.problems.push(format!("{file}: {v}"));
            }
        }
        self.problems.extend(report.problems);
        self.unchecked = report.unchecked;
        self.empty_only = report.empty_only;
    }
}

/// The database's own error, where an analysis reports one: the statement is one it refuses.
fn refusal(analysis: &Value) -> Option<String> {
    analysis["diagnostics"].as_array()?.iter().find(|d| d["server_code"].is_string()).map(|d| d["message"].as_str().unwrap_or("").to_string())
}

/// An error an analysis reports with no server's code (Reylo's code 6): on SQLite, whose errors
/// carry none, either the database's refusal or the engine's own failure, which the caller tells
/// apart by preparing the statement on the database.
pub(crate) fn uncoded_error(analysis: &Value) -> Option<String> {
    analysis["diagnostics"].as_array()?.iter().find(|d| d["code"] == 6 && !d["server_code"].is_string()).map(|d| d["message"].as_str().unwrap_or("").to_string())
}

/// What a problem says, without the names and numbers that change as a case shrinks: shrinking
/// keeps a candidate only where it fails with a problem of the same kind.
fn kind(problem: &str) -> String {
    let body = problem.split_once(": ").map(|(_, rest)| rest).unwrap_or(problem);
    // `with (…)` on Postgres, MySQL and SQLite, `(with …)` on ClickHouse.
    let (body, values) = body.split_once(" with (").or_else(|| body.split_once(" (with ")).unwrap_or((body, ""));
    let mut words: Vec<&str> = body.split_whitespace().collect();
    if matches!(words.first(), Some(&"column") | Some(&"parameter")) && words.len() > 1 {
        words.remove(1);
    }
    words.truncate(9);
    // How the run that failed was made, which a MySQL problem and the empty state's say after
    // the values: a problem of one way of running is not one of another.
    let how: Vec<&str> = values.rsplit_once(')').map(|(inside, _)| inside).unwrap_or(values).split("; ").skip(1).collect();
    let mut out: String = words.join(" ").chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect();
    for h in how {
        out.push_str(&format!("; {h}"));
    }
    out
}

/// The servers a run reaches, each connected on first use.
#[derive(Default)]
pub(super) struct Servers {
    url: Option<String>,
    mysql_url: Option<String>,
    clickhouse_url: Option<String>,
    postgres: Option<(tokio_postgres::Client, tokio_postgres::Config, i32)>,
    mysql: Option<crate::mysql::Server>,
    clickhouse: Option<crate::clickhouse::Server>,
}

/// Where a run goes: a dialect, and for SQLite whether it is libSQL's engine.
#[derive(Clone, Copy)]
pub(super) struct Target {
    dialect: Dialect,
    libsql: bool,
}

impl Target {
    fn parse(name: &str) -> Option<Target> {
        Some(match name {
            "postgres" => Target { dialect: Dialect::Postgres, libsql: false },
            "mysql" => Target { dialect: Dialect::Mysql, libsql: false },
            "sqlite" => Target { dialect: Dialect::Sqlite, libsql: false },
            "libsql" => Target { dialect: Dialect::Sqlite, libsql: true },
            "clickhouse" => Target { dialect: Dialect::Clickhouse, libsql: false },
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        if self.libsql { "libsql" } else { self.dialect.name() }
    }
}

impl Servers {
    /// A case directory's statements, checked on its dialect's server.
    async fn check(&mut self, target: Target, case: &Path, statements: &[(String, String)], timeout_ms: u64) -> Result<Checked, String> {
        match target.dialect {
            Dialect::Postgres => {
                if self.postgres.is_none() {
                    let url = self.url.clone().ok_or("a Postgres run needs --url (or ORACLE_URL): a throwaway server, never a shared one")?;
                    self.postgres = Some(crate::connect_admin(&url).await?);
                }
                let (client, config, _) = self.postgres.as_ref().expect("connected above");
                crate::generated_postgres(case, client, config, statements, timeout_ms).await
            }
            Dialect::Sqlite => crate::generated_sqlite(case, statements, timeout_ms),
            Dialect::Mysql => {
                if self.mysql.is_none() {
                    let url = self.mysql_url.clone().ok_or("a MySQL run needs --mysql-url (or ORACLE_MYSQL_URL): a throwaway server, never a shared one")?;
                    self.mysql = Some(crate::mysql::connect(&url).await?);
                }
                crate::mysql::generated(case, self.mysql.as_mut().expect("connected above"), statements, timeout_ms).await
            }
            Dialect::Clickhouse => {
                if self.clickhouse.is_none() {
                    let url = self.clickhouse_url.clone().ok_or("a ClickHouse run needs --clickhouse-url (or ORACLE_CLICKHOUSE_URL): a throwaway server, never a shared one")?;
                    self.clickhouse = Some(crate::clickhouse::connect(&url)?);
                }
                crate::clickhouse::generated(case, self.clickhouse.as_mut().expect("connected above"), statements, timeout_ms)
            }
        }
    }
}

/// A case directory in `oracle/cases/`'s layout: `setup.sql`, each statement, and the dialect.
pub(super) fn write_case(dir: &Path, target: Target, setup: &str, statements: &[(String, String)]) -> Result<(), String> {
    let _ = fs::remove_dir_all(dir);
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    fs::write(dir.join("setup.sql"), setup).map_err(|e| e.to_string())?;
    for (file, sql) in statements {
        fs::write(dir.join(file), format!("{sql}\n")).map_err(|e| e.to_string())?;
    }
    if target.dialect != Dialect::Postgres {
        fs::write(dir.join("dialect"), format!("{}\n", target.dialect.name())).map_err(|e| e.to_string())?;
    }
    if target.libsql {
        fs::write(dir.join("libsql"), "").map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The options of a run.
pub(super) struct Options {
    target: Target,
    seed: u64,
    /// How many cases to draw (100), or for the sweep how many of its cases to run (all).
    cases: Option<u64>,
    only: Option<u64>,
    statements: usize,
    shrinks: usize,
    timeout_ms: u64,
    out: PathBuf,
    work: PathBuf,
    /// Print each statement the database refused, with its error.
    show_refused: bool,
    /// Draw no new case after this many minutes.
    minutes: Option<u64>,
    /// When the run began, which `minutes` counts from.
    started: Instant,
}

impl Options {
    /// The options that draw case `k` again.
    fn replay(&self, k: u64) -> String {
        format!("--seed {} --case {k} --statements {} --timeout {}", self.seed, self.statements, self.timeout_ms)
    }

    /// Whether a shrink should stop: a quarter of an hour past the run's minutes, so that a job
    /// that draws for its minutes ends inside the time it was given.
    fn late(&self) -> bool {
        self.minutes.is_some_and(|m| self.started.elapsed().as_secs() >= (m + 15) * 60)
    }
}

/// The schema a tape draws, and its setup.
fn draw_schema(dialect: Dialect, d: &mut Draw) -> sql::Schema {
    Gen::new(d, dialect).schema()
}

fn draw_statement(dialect: Dialect, schema: &sql::Schema, d: &mut Draw) -> String {
    Gen::new(d, dialect).statement(schema)
}

/// What a run found, for its last lines.
#[derive(Default)]
struct Tally {
    cases: usize,
    setups_refused: usize,
    statements: usize,
    refused: usize,
    failed: usize,
    ran: usize,
    /// Of those that ran, the ones that ran only on empty tables.
    empty_only: usize,
    failures: usize,
    /// The engine's errors on statements the database took, by kind: a count and the first statement.
    engine_errors: BTreeMap<String, (usize, String)>,
    /// The databases' refusals, by kind, which say where the generator writes what the dialect does not take.
    refusals: BTreeMap<String, usize>,
    /// Why statements never ran, by kind.
    never_ran: BTreeMap<String, usize>,
}

/// An error's text without its numbers, names and quoted parts, to count errors by kind.
pub(super) fn error_kind(e: &str) -> String {
    let mut out = String::new();
    let mut quoted = None;
    for c in e.chars() {
        match quoted {
            Some(q) if c == q => {
                quoted = None;
                out.push('…');
            }
            Some(_) => {}
            None if c == '"' || c == '\'' || c == '`' => quoted = Some(c),
            None if c.is_ascii_digit() => {
                if !out.ends_with('#') {
                    out.push('#');
                }
            }
            None => out.push(c),
        }
    }
    out.chars().take(110).collect()
}

pub(crate) async fn main(args: &[String]) -> ExitCode {
    let mut servers = Servers { url: std::env::var("ORACLE_URL").ok(), mysql_url: std::env::var("ORACLE_MYSQL_URL").ok(), clickhouse_url: std::env::var("ORACLE_CLICKHOUSE_URL").ok(), ..Servers::default() };
    let mut target = None;
    let mut sweep = None;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut o = Options { target: Target { dialect: Dialect::Postgres, libsql: false }, seed: now, cases: None, only: None, statements: 20, shrinks: 400, timeout_ms: 2000, out: PathBuf::from("oracle/generated"), work: std::env::temp_dir().join("reylo-oracle-generated"), show_refused: false, minutes: None, started: Instant::now() };
    let mut it = args.iter();
    let number = |v: Option<&String>, flag: &str| -> Result<u64, String> { v.and_then(|v| v.parse().ok()).ok_or_else(|| format!("{flag} takes a number")) };
    while let Some(arg) = it.next() {
        let outcome: Result<(), String> = (|| {
            match arg.as_str() {
                "--generate" => target = Some(it.next().and_then(|n| Target::parse(n)).ok_or("--generate takes postgres, mysql, sqlite, libsql or clickhouse")?),
                "--sweep" => sweep = Some(it.next().and_then(|n| Target::parse(n)).ok_or("--sweep takes postgres, mysql, sqlite, libsql or clickhouse")?),
                "--url" => servers.url = it.next().cloned(),
                "--mysql-url" => servers.mysql_url = it.next().cloned(),
                "--clickhouse-url" => servers.clickhouse_url = it.next().cloned(),
                "--seed" => o.seed = number(it.next(), "--seed")?,
                "--cases" => o.cases = Some(number(it.next(), "--cases")?),
                "--case" => o.only = Some(number(it.next(), "--case")?),
                "--statements" => o.statements = number(it.next(), "--statements")? as usize,
                "--shrinks" => o.shrinks = number(it.next(), "--shrinks")? as usize,
                "--timeout" => o.timeout_ms = number(it.next(), "--timeout")?.max(1),
                "--show-refused" => o.show_refused = true,
                "--minutes" => o.minutes = Some(number(it.next(), "--minutes")?),
                "--out" => o.out = PathBuf::from(it.next().ok_or("--out takes a directory")?),
                other => return Err(format!("{other}: not an option of --generate or --sweep")),
            }
            Ok(())
        })();
        if let Err(e) = outcome {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    }
    if let Some(t) = sweep {
        o.target = t;
        return sweep::run(&mut servers, &o).await;
    }
    let Some(t) = target else {
        eprintln!("--generate takes a dialect");
        return ExitCode::from(2);
    };
    o.target = t;
    generate(&mut servers, &o).await
}

/// The statements a case draws: each from a stream of its own, so that each shrinks alone.
fn case_statements(o: &Options, case: u64, schema: &sql::Schema) -> Vec<(String, String, Vec<u64>)> {
    (0..o.statements)
        .map(|i| {
            let mut d = Draw::random(mix(&[o.seed, case, i as u64 + 1]));
            let sql = draw_statement(o.target.dialect, schema, &mut d);
            (format!("s{i:02}.sql"), sql, d.tape().to_vec())
        })
        .collect()
}

async fn generate(servers: &mut Servers, o: &Options) -> ExitCode {
    let target = o.target;
    let count = o.cases.unwrap_or(100);
    println!("generating {} cases of {} statement(s) on {}, seed {}", o.only.map(|_| 1).unwrap_or(count), o.statements, target.name(), o.seed);
    let started = o.started;
    let mut tally = Tally::default();
    let cases: Vec<u64> = match o.only {
        Some(k) => vec![k],
        None => (0..count).collect(),
    };
    for k in cases {
        if o.minutes.is_some_and(|m| started.elapsed().as_secs() >= m * 60) {
            println!("stopped drawing after {} minute(s)", o.minutes.unwrap_or(0));
            break;
        }
        let mut d = Draw::random(mix(&[o.seed, k, 0]));
        let schema = draw_schema(target.dialect, &mut d);
        let schema_tape = d.tape().to_vec();
        let setup = schema.setup();
        let drawn = case_statements(o, k, &schema);
        let statements: Vec<(String, String)> = drawn.iter().map(|(f, s, _)| (f.clone(), s.clone())).collect();
        let dir = o.work.join(format!("g_{}_{}_{k}", target.name(), o.seed));
        if let Err(e) = write_case(&dir, target, &setup, &statements) {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
        tally.cases += 1;
        let checked = match servers.check(target, &dir, &statements, o.timeout_ms).await {
            Ok(c) => c,
            Err(e) if e.starts_with("setup.sql") => {
                tally.setups_refused += 1;
                *tally.refusals.entry(format!("setup: {}", error_kind(&e))).or_default() += 1;
                continue;
            }
            Err(e) => {
                tally.failures += 1;
                println!("FAILED {} {}: the run failed before its checks: {e}", target.name(), o.replay(k));
                kept(o, k, "case", &setup, &statements, &format!("the run failed before its checks: {e}"));
                continue;
            }
        };
        tally.statements += statements.len();
        tally.refused += checked.refused.len();
        tally.failed += checked.failed.len();
        tally.ran += checked.analyzed.len() - checked.unchecked.len().min(checked.analyzed.len());
        tally.empty_only += checked.empty_only.len();
        for (file, why) in &checked.refused {
            *tally.refusals.entry(error_kind(why)).or_default() += 1;
            if o.show_refused {
                let sql = statements.iter().find(|(f, _)| f == file).map(|(_, s)| s.as_str()).unwrap_or("");
                println!("refused: {}
    {sql}", why.replace('\n', " "));
            }
        }
        if o.show_refused {
            for (file, why) in &checked.unchecked {
                let sql = statements.iter().find(|(f, _)| f == file).map(|(_, s)| s.as_str()).unwrap_or("");
                println!("never ran: {}
    {sql}", why.replace('\n', " "));
            }
        }
        for (_, why) in &checked.unchecked {
            *tally.never_ran.entry(error_kind(why)).or_default() += 1;
        }
        for (_, sql, e) in &checked.failed {
            tally.engine_errors.entry(error_kind(e)).or_insert((0, sql.clone())).0 += 1;
        }
        println!("case {k}: {} statement(s), {} refused, {} the engine could not analyze, {} never ran, {} problem(s)", statements.len(), checked.refused.len(), checked.failed.len(), checked.unchecked.len(), checked.problems.len());
        // Each statement that failed is shrunk, by its first problem, unless one of the same kind
        // already shrank in this case. One that does not fail again alone is kept as drawn.
        let mut shrunk_kinds = HashSet::new();
        for (file, sql, tape) in &drawn {
            let Some(problem) = checked.problems.iter().find(|p| p.starts_with(&format!("{file}: "))) else { continue };
            tally.failures += 1;
            let kind = kind(problem);
            println!("FAILED {} {} {file}: {problem}", target.name(), o.replay(k));
            println!("    {sql}");
            if shrunk_kinds.contains(&kind) {
                println!("  a failure of a kind this case shrank already; kept as drawn in {}", kept(o, k, file.trim_end_matches(".sql"), &setup, &[(file.clone(), sql.clone())], problem).display());
                continue;
            }
            match shrink(servers, o, k, file, sql, &schema_tape, tape, &kind).await {
                Ok(Some((dir, setup, statement, problem))) => {
                    shrunk_kinds.insert(kind);
                    println!("  shrunk to {}: {problem}", dir.display());
                    for line in setup.lines() {
                        println!("    {line}");
                    }
                    println!("    -- {file}\n    {statement}");
                }
                Ok(None) => println!("  did not fail again alone; kept as drawn in {}", kept(o, k, file.trim_end_matches(".sql"), &setup, &[(file.clone(), sql.clone())], problem).display()),
                Err(e) => println!("  shrinking stopped ({e}); kept as drawn in {}", kept(o, k, file.trim_end_matches(".sql"), &setup, &[(file.clone(), sql.clone())], problem).display()),
            }
        }
        let untied: Vec<&String> = checked.problems.iter().filter(|p| !drawn.iter().any(|(f, _, _)| p.starts_with(&format!("{f}: ")))).collect();
        for p in &untied {
            tally.failures += 1;
            println!("FAILED {} {}: {p}", target.name(), o.replay(k));
        }
        if let Some(p) = untied.first() {
            println!("  kept as drawn in {}", kept(o, k, "case", &setup, &statements, p).display());
        }
    }
    println!("{} case(s) in {:.0?}: {} statement(s), {} the database refused, {} the engine could not analyze, {} ran ({} only on empty tables, every seeded run failing); {} setup(s) refused", tally.cases, started.elapsed(), tally.statements, tally.refused, tally.failed, tally.ran, tally.empty_only, tally.setups_refused);
    if !tally.engine_errors.is_empty() {
        println!("the engine's errors on statements the database took:");
        for (e, (n, sql)) in &tally.engine_errors {
            println!("  {n} × {e}\n      e.g. {sql}");
        }
    }
    for (title, counts) in [("the database's commonest refusals:", &tally.refusals), ("why statements never ran, commonest first:", &tally.never_ran)] {
        if counts.is_empty() {
            continue;
        }
        let mut by_count: Vec<(&String, &usize)> = counts.iter().collect();
        by_count.sort_by(|a, b| b.1.cmp(a.1));
        println!("{title}");
        for (e, n) in by_count.into_iter().take(12) {
            println!("  {n} × {}", e.replace('\n', " "));
        }
    }
    println!("{} failure(s), seed {}", tally.failures, o.seed);
    if tally.failures > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// What a shrinking candidate draws: its tapes as replayed, its setup and statement, and the
/// problem of the kind sought, where it fails with one.
type Found = (Vec<u64>, Vec<u64>, String, String, String);

/// Replays both tapes as one case of one statement: whether it fails as the failure shrunk did.
#[allow(clippy::too_many_arguments)]
async fn attempt(servers: &mut Servers, o: &Options, dir: &Path, schema_tape: &[u64], tape: &[u64], kind_of: &str, tried: &mut HashSet<(String, String)>, runs: &mut usize) -> Result<Option<Found>, String> {
    let target = o.target;
    let mut sd = Draw::replay(schema_tape);
    let schema = draw_schema(target.dialect, &mut sd);
    let mut td = Draw::replay(tape);
    let statement = draw_statement(target.dialect, &schema, &mut td);
    let setup = schema.setup();
    if !tried.insert((setup.clone(), statement.clone())) {
        return Ok(None);
    }
    *runs += 1;
    Ok(fails(servers, o, dir, &setup, &statement, kind_of).await?.map(|p| (sd.tape().to_vec(), td.tape().to_vec(), setup, statement, p)))
}

/// A setup and a statement run as a case of their own: its problem of the kind sought, if it has one.
async fn fails(servers: &mut Servers, o: &Options, dir: &Path, setup: &str, statement: &str, kind_of: &str) -> Result<Option<String>, String> {
    let statements = vec![("statement.sql".to_string(), statement.to_string())];
    write_case(dir, o.target, setup, &statements)?;
    let checked = match servers.check(o.target, dir, &statements, o.timeout_ms).await {
        Ok(c) => c,
        Err(e) if e.starts_with("setup.sql") => return Ok(None),
        Err(e) => return Err(e),
    };
    Ok(checked.problems.into_iter().find(|p| kind(p) == kind_of))
}

/// A failure kept as it was drawn, in `--out`, where it was not shrunk: its directory.
fn kept(o: &Options, k: u64, what: &str, setup: &str, statements: &[(String, String)], problem: &str) -> PathBuf {
    let out = o.out.join(format!("generated_{}_{}_{k}_{what}", o.target.name(), o.seed));
    let header = format!("-- Drawn by reylo-oracle --generate {} {}, not shrunk:\n-- {}\n", o.target.name(), o.replay(k), problem.replace('\n', " "));
    if let Err(e) = write_case(&out, o.target, &format!("{header}{setup}"), statements) {
        println!("  {e}");
    }
    out
}

/// A failing statement shrunk: its schema's tape and its own made smaller while the case still
/// fails with a problem of the same kind, then written to `--out`. None where it does not fail
/// again alone.
#[allow(clippy::too_many_arguments)]
async fn shrink(servers: &mut Servers, o: &Options, k: u64, file: &str, drawn: &str, schema_tape: &[u64], tape: &[u64], kind_of: &str) -> Result<Option<(PathBuf, String, String, String)>, String> {
    let target = o.target;
    let dir = o.work.join(format!("s_{}_{}_{k}", target.name(), o.seed));
    let mut tried: HashSet<(String, String)> = HashSet::new();
    let mut runs = 0usize;
    let Some(mut best) = attempt(servers, o, &dir, schema_tape, tape, kind_of, &mut tried, &mut runs).await? else { return Ok(None) };
    let mut improved = true;
    while improved && runs < o.shrinks && !o.late() {
        improved = false;
        // The statement first, then the schema, each from its simplest candidate on.
        for side in [1, 0] {
            let current = if side == 1 { best.1.clone() } else { best.0.clone() };
            for candidate in candidates(&current) {
                if runs >= o.shrinks {
                    break;
                }
                let (s, t) = if side == 1 { (best.0.clone(), candidate) } else { (candidate, best.1.clone()) };
                if let Some(found) = attempt(servers, o, &dir, &s, &t, kind_of, &mut tried, &mut runs).await? {
                    let simpler = found.2.len() + found.3.len() <= best.2.len() + best.3.len();
                    if simpler {
                        best = found;
                        improved = true;
                        break;
                    }
                }
            }
            if improved {
                break;
            }
        }
    }
    // Then each line of the setup the failure does not need, a table or a view the statement does
    // not read: the schema's tape cannot drop one without drawing everything after it anew.
    let (_, _, mut setup, statement, mut problem) = best;
    let mut pruned = true;
    while pruned && runs < o.shrinks * 2 && !o.late() {
        pruned = false;
        let lines: Vec<&str> = setup.lines().collect();
        for at in (0..lines.len()).rev() {
            let candidate: String = lines.iter().enumerate().filter(|(i, _)| *i != at).map(|(_, l)| format!("{l}\n")).collect();
            runs += 1;
            if let Some(p) = fails(servers, o, &dir, &candidate, &statement, kind_of).await? {
                setup = candidate;
                problem = p;
                pruned = true;
                break;
            }
        }
    }
    let name = format!("generated_{}_{}_{k}_{}", target.name(), o.seed, file.trim_end_matches(".sql"));
    let out = o.out.join(&name);
    // The statement as drawn too, which the shrunk one stands for: a shrink keeps the kind of
    // problem, which another bug of the same kind may share.
    let header = format!("-- Drawn by reylo-oracle --generate {} {} ({file}), then shrunk:\n-- {}\n-- It was drawn as: {}\n", target.name(), o.replay(k), problem.replace('\n', " "), drawn.replace('\n', " "));
    write_case(&out, target, &format!("{header}{setup}"), &[("statement.sql".to_string(), statement.clone())])?;
    let _ = fs::remove_dir_all(&dir);
    Ok(Some((out, setup, statement, format!("{problem} (after {runs} run(s))"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_problem_keeps_its_kind_as_it_shrinks() {
        assert_eq!(kind("s03.sql: column c2 typed non-null is NULL with (1, 'a')"), kind("statement.sql: column c0 typed non-null is NULL with ()"));
        assert_eq!(kind("s03.sql: proven one, returned 0 rows with (); every table empty"), "proven one, returned # rows");
        assert_ne!(kind("s03.sql: column c2 typed non-null is NULL"), kind("s03.sql: proven one, returned 2 rows"));
        assert_eq!(kind("s01.sql: column c0 typed text came back as bytea (protocol type 253) with (X'00'; written into the text)"), "column typed text came back as bytea (protocol type; written into the text");
        assert_ne!(kind("s: proven one, returned 0 rows with (1)"), kind("s: proven one, returned 0 rows with (1; every table empty)"));
        assert_eq!(kind("s07.sql: column c1 came back as a Nullable(String), typed String (with p1 = -1; every table empty)"), "column came back as a Nullable(String), typed String; every table empty");
    }

    #[test]
    fn errors_are_counted_by_kind() {
        assert_eq!(error_kind("column \"c0\" does not exist at 12"), "column … does not exist at #");
    }
}
