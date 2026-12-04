//! Where in a statement's text each of its scans is ([`reylo_engine::scans`]): the table the plan
//! reads whole, found among the statement's table references by the name the plan gives it.

use crate::lsp::reading::{for_grammar, scopes, tokens};
use reylo_engine::scans::Scan;
use syntax::Dialect;

/// The lines that report each scan of the statement `sql`, as a compiler reports a place in a file:
/// `file:line:column:`, then the message (after `warning:` where `warning`), then the statement's
/// line with the table's name marked.
pub fn reported(dialect: &str, file: Option<&str>, sql: &str, scans: &[Scan], warning: bool) -> Vec<String> {
    use reylo_migrate::commands::paint;
    let grammar = grammar(dialect);
    let mut out = Vec::new();
    for scan in scans {
        let (start, end) = located(grammar, sql, scan);
        let message = scan.message(database_name(dialect));
        let mut lines = crate::analyze::placed(file, sql, start, end, &message, |marks| paint("yellow", &marks));
        // The place in bold, and the label, as a compiler paints them.
        let (place, rest) = lines[0].split_at(lines[0].len() - message.len() - 1);
        let label = if warning { format!("{} ", paint("bold", &paint("yellow", "warning:"))) } else { String::new() };
        lines[0] = format!("{} {label}{}", paint("bold", place), rest.trim_start());
        out.extend(lines);
    }
    out
}

/// The database, as a scan's message names it.
pub fn database_name(dialect: &str) -> &'static str {
    match dialect {
        "postgres" => "Postgres",
        "mysql" => "MySQL",
        "clickhouse" => "ClickHouse",
        _ => "SQLite",
    }
}

/// The grammar a dialect's statements are read with.
pub fn grammar(dialect: &str) -> Dialect {
    match dialect {
        "postgres" => Dialect::Postgres,
        "mysql" => Dialect::Mysql,
        "clickhouse" => Dialect::ClickHouse,
        _ => Dialect::Sqlite,
    }
}

/// The byte range in `sql` of the table a scan reads: the first reference the plan's name for it
/// answers to (its alias, where the plan gives one), else the first that names the table. A scan
/// no reference answers to, as in a view's body, is placed at the statement's first word.
pub fn located(dialect: Dialect, sql: &str, scan: &Scan) -> (usize, usize) {
    let text = for_grammar(dialect, sql);
    let tree = syntax::parse(dialect, &text);
    let toks = tokens(dialect, &tree, sql);
    let read = scopes(dialect, &toks);
    let sources = read.queries.iter().flat_map(|q| &q.sources);
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let by_alias = scan.alias.as_deref().and_then(|alias| sources.clone().find(|s| s.alias.as_deref().is_some_and(|a| same(a, alias))));
    let by_name = || sources.clone().find(|s| same(&s.name, &scan.table) && s.alias.as_deref().is_none_or(|a| scan.alias.is_none() || same(a, scan.named())));
    let by_table = || sources.clone().find(|s| same(&s.name, &scan.table));
    match by_alias.or_else(by_name).or_else(by_table) {
        Some(source) => (source.at.0 as usize, source.at.1 as usize),
        None => toks.first().map_or((0, sql.len()), |t| (t.start as usize, t.end as usize)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(table: &str, alias: Option<&str>) -> Scan {
        Scan { table: table.into(), alias: alias.map(String::from), join: false, condition: None, columns: vec![] }
    }

    fn at<'s>(dialect: Dialect, sql: &'s str, s: &Scan) -> &'s str {
        let (start, end) = located(dialect, sql, s);
        &sql[start..end]
    }

    #[test]
    fn a_scan_is_placed_on_the_table_its_alias_names() {
        let sql = "select m.provider, count(*) as calls\nfrom models m\njoin calls c on c.model = m.name\nwhere m.provider = :provider";
        let (start, _) = located(Dialect::Postgres, sql, &scan("calls", Some("c")));
        assert_eq!(&sql[start..start + 7], "calls c");
        assert_eq!(at(Dialect::Postgres, sql, &scan("models", Some("m"))), "models");
    }

    #[test]
    fn a_scan_with_no_alias_is_placed_on_its_tables_name_in_every_statement_kind() {
        for (dialect, sql) in [(Dialect::Postgres, "select id from calls where status = :status"), (Dialect::Sqlite, "delete from calls where at < :before"), (Dialect::Mysql, "update calls set status = 'closed' where status = :status"), (Dialect::Postgres, "select id from \"Calls\" where status = $1")] {
            let table = if sql.contains("\"Calls\"") { "Calls" } else { "calls" };
            assert!(at(dialect, sql, &scan(table, None)).trim_matches('"') == table, "{sql}");
        }
    }
}
