//! `reylo lint`: each table a project's statements read every row of where an index could narrow
//! the read, from the database's own plan of each statement ([`reylo_engine::scans`]), and an exit
//! of 1 when there is one, for CI.

use crate::analyze::Target;
use reylo_engine::Failure;
use reylo_engine_core::api::utf16_offset;
use reylo_engine_core::types::{Diagnostic, DialectVersion};
use reylo_migrate::commands::paint;

pub const USAGE: &str = "Usage: reylo lint <file.sql | directory | 'glob' | -> ... [--url <url>]

Checks each statement with EXPLAIN and reports filters or joins that read a whole table
without an index. Nothing runs and no rows are needed, so a development database works.

Directories are searched for .sql files, quoted globs are expanded by Reylo, and - reads
one statement from standard input. Supports Postgres, MySQL and SQLite, not ClickHouse.

Exit codes:
  0  An index can serve every checked filter and join
  1  At least one unindexed filter or join, or a statement error
  2  Cannot reach the database or read the input";

pub fn run(args: &[String]) -> i32 {
    let mut url: Option<String> = None;
    let mut paths: Vec<String> = Vec::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("{USAGE}");
                return 0;
            }
            "--url" => match rest.next() {
                Some(value) => url = Some(value.clone()),
                None => return usage("--url takes a value"),
            },
            _ if arg.starts_with("--url=") => url = Some(arg["--url=".len()..].to_string()),
            _ if arg.starts_with('-') && arg != "-" => return usage(&format!("unknown option {arg}")),
            _ => paths.push(arg.clone()),
        }
    }
    if paths.is_empty() {
        return usage("name a .sql file, a directory, or - for standard input");
    }
    let target = match Target::read("lint", None, &paths, url) {
        Ok(target) => target,
        Err(message) => return fail(&message),
    };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
    runtime.block_on(lint_all(&target))
}

async fn lint_all(target: &Target) -> i32 {
    // ClickHouse's one index is the sort key its parts are stored in, and an analytic query reads
    // every part of a table as its ordinary plan, so there is nothing to check.
    if target.dialect == "clickhouse" {
        eprintln!("reylo lint: ClickHouse isn't checked: its only index is the sort key, and reading a whole table is normal there");
        return 0;
    }
    if target.dialect == "sqlserver" {
        eprintln!("reylo lint: SQL Server isn't checked yet: its query plans aren't read");
        return 0;
    }
    let mut session = match target.open().await {
        Ok(session) => session,
        Err(message) => return fail(&message),
    };
    let (dialect, total) = (target.dialect, target.inputs.len());
    let version = DialectVersion { name: dialect.to_string(), version: session.version().to_string() };
    let (mut scanning, mut unread, mut partial) = (0, 0, 0);
    for input in &target.inputs {
        let at = |failure: &Failure| match &input.file {
            Some(file) => format!("{file}: {failure}"),
            None => failure.to_string(),
        };
        let analysis = match session.analyze(&input.sql).await {
            Ok(analysis) => analysis,
            Err(failure @ (Failure::Unreachable(_) | Failure::Refused(_) | Failure::NotMysql(_))) => return fail(&at(&failure)),
            Err(Failure::Locked(message) | Failure::Error(message)) => {
                unread += 1;
                print_diagnostics(input.file.as_deref(), &input.sql, &[Diagnostic { message, start: 0, end: utf16_offset(&input.sql, input.sql.len()), code: None }]);
                continue;
            }
        };
        // A statement the database refuses has no plan to read.
        if !analysis.diagnostics.is_empty() {
            unread += 1;
            print_diagnostics(input.file.as_deref(), &input.sql, &analysis.descriptor(&input.sql, version.clone()).diagnostics);
            continue;
        }
        let planned = match session.scans(&input.sql, &analysis).await {
            Ok(planned) => planned,
            Err(failure) => return fail(&at(&failure)),
        };
        if !planned.scans.is_empty() {
            scanning += 1;
        }
        for line in crate::scans::reported(dialect, input.file.as_deref(), &input.sql, &planned.scans, false) {
            println!("{line}");
        }
        if let Some(why) = planned.unchecked {
            partial += 1;
            println!("{}", paint("dim", &format!("» {} stopped planning {} {why}", crate::scans::database_name(dialect), input.file.as_deref().unwrap_or("the statement"))));
        }
    }
    let statements = |n: usize| if n == 1 { "1 statement".to_string() } else { format!("{n} statements") };
    if scanning + unread > 0 {
        println!();
    }
    if scanning > 0 {
        let read = if scanning == 1 { "reads" } else { "read" };
        println!("{} Missing indexes: {scanning} of {} {read} every row of a table", paint("red", "✗"), statements(total));
    }
    if unread > 0 {
        let has = if unread == 1 { "has" } else { "have" };
        println!("{} Not checked: {} {has} an error", paint("red", "✗"), statements(unread));
    }
    // A statement MySQL planned only in part is no statement every filter of which an index serves.
    if scanning + unread == 0 && total > partial {
        println!("{} An index can serve every filter and join in {}", paint("green", "✓"), statements(total - partial));
    }
    i32::from(scanning + unread > 0)
}

/// A statement's diagnostics, on standard output with the findings, as `reylo analyze` writes them
/// on standard error.
fn print_diagnostics(file: Option<&str>, sql: &str, diagnostics: &[Diagnostic]) {
    for line in crate::analyze::reported(file, sql, diagnostics) {
        println!("{line}");
    }
}

fn usage(message: &str) -> i32 {
    eprintln!("reylo lint: {message}\n\n{USAGE}");
    2
}

fn fail(message: &str) -> i32 {
    eprintln!("reylo lint: {message}");
    2
}
