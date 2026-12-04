//! How a statement's name of a table, an alias, a derived table, a WITH query or a schema reaches
//! what it names. MySQL compares these by case where `lower_case_table_names` is 0, as on Linux,
//! and without regard to case where it is 1 or 2, as on Windows and macOS, and the engine does not
//! ask which: `t A join t a` is two FROM items on the first and refused on the others, and a
//! `from c` beside `with C as (…)` reads a table on the first and the WITH query on the others. A
//! name reaches an item here only where it does on both. A column's name is compared without regard
//! to case on every server, and stays folded where it is read.
//!
//! A server that folds names folds letters past ASCII too, comparing with `utf8mb3_tolower_ci`, so
//! `Ä` and `ä` are one name there ([`may_match`]).

/// A table as a FROM or a column reference names it: its schema where the name gives one (`app.users`), and its own name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TableName<'a> {
    pub(crate) schema: Option<&'a str>,
    pub(crate) table: &'a str,
}

impl<'a> TableName<'a> {
    /// The table a FROM item's name names: `t` or `schema.t`, and `None` for any other form.
    pub(crate) fn of(name: &'a syntax::mysql::ast::ObjectName) -> Option<TableName<'a>> {
        use syntax::mysql::ast::ObjectNamePart::Identifier;
        match name.0.as_slice() {
            [Identifier(t)] => Some(TableName { schema: None, table: &t.value }),
            [Identifier(s), Identifier(t)] => Some(TableName { schema: Some(&s.value), table: &t.value }),
            _ => None,
        }
    }
}

/// A column reference, as the table that qualifies it, with that table's schema where it gives one, and the column's name: `role`, `u.role`, `app.users.role`. `None` for anything else.
pub(crate) fn column_reference(e: &syntax::mysql::ast::Expr) -> Option<(Option<TableName<'_>>, &str)> {
    use syntax::mysql::ast::Expr;
    match e {
        Expr::Identifier(column) => Some((None, &column.value)),
        Expr::CompoundIdentifier(parts) => match parts.as_slice() {
            [t, c] => Some((Some(TableName { schema: None, table: &t.value }), &c.value)),
            [s, t, c] => Some((Some(TableName { schema: Some(&s.value), table: &t.value }), &c.value)),
            _ => None,
        },
        Expr::Nested(inner) => column_reference(inner),
        _ => None,
    }
}

/// Whether two names may be one on some server: equal without regard to ASCII case, or, where
/// either holds a letter past ASCII, as many characters long with each pair of characters one
/// that a server's folding may make equal: two past ASCII, or one past ASCII whose own lower or
/// upper case holds the other, as `İ` holds `i` and the Kelvin sign `k`.
pub(crate) fn may_match(a: &str, b: &str) -> bool {
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    if a.is_ascii() && b.is_ascii() {
        return false;
    }
    let folds = |x: char, y: char| match (x.is_ascii(), y.is_ascii()) {
        (true, true) => x.eq_ignore_ascii_case(&y),
        (false, false) => true,
        (true, false) => y.to_lowercase().chain(y.to_uppercase()).any(|c| c.eq_ignore_ascii_case(&x)),
        (false, true) => x.to_lowercase().chain(x.to_uppercase()).any(|c| c.eq_ignore_ascii_case(&y)),
    };
    a.chars().count() == b.chars().count() && a.chars().zip(b.chars()).all(|(x, y)| folds(x, y))
}

/// The position, among one scope's names as written, of the one `name` reaches: the only one it
/// may match ([`may_match`]). `None` where none does, and where two do: a server that keeps
/// case takes the one spelled the same, and one that folds names takes whichever has the column,
/// for a table's alias stands beside a derived table's, a WITH query's or a JSON_TABLE's that
/// differs from it in case alone, or not at all.
pub(crate) fn item<'a>(names: impl IntoIterator<Item = &'a str>, name: &str) -> Option<usize> {
    let mut matched = names.into_iter().enumerate().filter(|(_, n)| may_match(n, name)).map(|(i, _)| i);
    match (matched.next(), matched.next()) {
        (Some(i), None) => Some(i),
        _ => None,
    }
}

/// Per name the catalog was asked for, as written, the names the rows it answered came back
/// under. The catalog compares names as the server does, so a row under another case came back for
/// the name asked on a server that folds names, and on one that keeps case only the name itself
/// comes back.
#[derive(Debug, Default)]
pub(crate) struct Answers(pub(crate) std::collections::HashMap<String, Vec<String>>);

impl Answers {
    /// The server's name for the table a statement names `asked`: the one name its rows came back
    /// under. `None` where the catalog was not asked for it, or answered with no row, as for a
    /// TEMPORARY table, which `information_schema` does not list.
    pub(crate) fn name(&self, asked: &str) -> Option<&str> {
        match self.0.get(asked)?.as_slice() {
            [one] => Some(one),
            _ => None,
        }
    }

    pub(crate) fn extend(&mut self, other: Answers) {
        self.0.extend(other.0);
    }
}

/// What a bare name in FROM reads, given the names of the WITH queries in scope, outermost first.
#[derive(Debug, PartialEq)]
pub(crate) enum Reads {
    /// The WITH query at this position.
    With(usize),
    /// A table, or a view, of that name.
    Table,
    /// Not known: the innermost WITH query the name may match ([`may_match`]) is what a
    /// server that folds names reads, and one that keeps case reads it only where it is spelled the
    /// same, else a WITH query further out or a table.
    Unknown,
}

/// What a bare name in FROM reads among the WITH queries `ctes` names ([`Reads`]).
pub(crate) fn with_query<'a>(ctes: impl IntoIterator<Item = &'a str>, name: &str) -> Reads {
    match ctes.into_iter().enumerate().filter(|(_, c)| may_match(c, name)).last() {
        Some((i, c)) if c == name => Reads::With(i),
        Some(_) => Reads::Unknown,
        None => Reads::Table,
    }
}

/// A name as MySQL reads it: in backquotes, in double quotes under ANSI_QUOTES, or in single quotes
/// (a character set's), its quote doubled inside.
pub(crate) fn unquote(text: &str) -> String {
    for q in ['`', '"', '\''] {
        if let Some(inner) = text.strip_prefix(q).and_then(|t| t.strip_suffix(q)).filter(|_| text.len() > 1) {
            return inner.replace(&format!("{q}{q}"), &q.to_string());
        }
    }
    text.to_string()
}

/// What a table of a database the statement names is known by among the tables whose columns the
/// engine reads ([`crate::mysql_shape::Columns`]): the database's name and the table's, a NUL
/// apart, which no name holds. A table of the session's database is known by its name alone.
pub(crate) fn of_database(database: &str, table: &str) -> String {
    format!("{database}\0{table}")
}

/// The session's database, and how the server compares names, asked once a session where a
/// statement names a database ([`own_database_prefixes`]). `database()` is NULL where the session
/// has none.
pub(crate) const CURRENT_DATABASE_QUERY: &str = "select database(), @@lower_case_table_names";

/// The session's database, as [`CURRENT_DATABASE_QUERY`] answers.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Current {
    name: String,
    /// Whether the server compares names without regard to case (`lower_case_table_names` 1 or 2).
    folds: bool,
}

impl Current {
    /// `None` where the session has no database, or the server did not answer.
    pub(crate) fn of(rows: &[Vec<serde_json::Value>]) -> Option<Current> {
        let row = rows.first()?;
        let name = row.first().and_then(reylo_engine_core::host::as_str)?.to_string();
        let folds = row.get(1).and_then(reylo_engine_core::host::as_u32).is_some_and(|n| n != 0);
        Some(Current { name, folds })
    }

    /// Whether a database a statement names is the session's: spelled the same, or, on a server
    /// that compares names without regard to case, the same but for the case of ASCII letters.
    /// That is narrower than the server's folding, which only leaves a name it misses read as
    /// another database's.
    pub(crate) fn is(&self, database: &str) -> bool {
        database == self.name || self.folds && database.eq_ignore_ascii_case(&self.name)
    }
}

/// A database's name written before a table's: in a table's name (`app.users`, in FROM, an
/// INSERT, an UPDATE or a DELETE, its targets included), a column reference (`app.users.id`) or a wildcard
/// (`app.users.*`). The database and the table as they read, and the span of the database's name
/// and the period after it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Prefix {
    pub(crate) database: String,
    pub(crate) table: String,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

/// Where the statement names a table by its database ([`database_prefixes`]), and what else in it
/// may be named like a table: an alias, of a table, a derived table or a JSON_TABLE.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Prefixes {
    /// In a table's name: in FROM, an INSERT, an UPDATE or a DELETE.
    pub(crate) tables: Vec<Prefix>,
    /// In a column reference or a wildcard.
    pub(crate) columns: Vec<Prefix>,
    pub(crate) aliases: Vec<String>,
}

impl Prefixes {
    pub(crate) fn is_empty(&self) -> bool {
        self.tables.is_empty() && self.columns.is_empty()
    }
}

/// Each database's name a statement writes before a table's ([`Prefixes`]). A name whose table a
/// WITH query anywhere in the statement may be named alike is left out: `app.t` reads the table
/// where `t` would read the WITH query. So is `app.dual`, unquoted, since `dual` alone is no
/// table. A function's schema (`app.f()`) is no table's: written, it reaches the stored function
/// where the bare name may reach a built-in. A statement the grammar does not read has none.
pub(crate) fn database_prefixes(sql: &str, options: syntax::mysql::Options) -> Prefixes {
    if !sql.contains('.') {
        return Prefixes::default();
    }
    let tree = syntax::mysql::parse_tree_with(sql, options);
    if !tree.errors.is_empty() {
        return Prefixes::default();
    }
    let kind = |id: syntax::NodeId| syntax::mysql::kind_name(tree.node(id).kind);
    let ids = 0..tree.nodes.len() as syntax::NodeId;
    let with_queries: Vec<String> = ids.clone().filter(|&id| kind(id) == "CommonTableExpr").filter_map(|id| tree.children(id).first().map(|&c| unquote(tree.slice(c)))).collect();
    let mut out = Prefixes::default();
    for id in ids {
        let c = tree.children(id);
        let shape: Vec<&str> = c.iter().map(|&k| kind(k)).collect();
        let column = match (kind(id), shape.as_slice()) {
            ("TableName", ["Identifier", "'.'", "Identifier"]) | ("TableNameOptWild", ["Identifier", "'.'", "Identifier", "OptWild"]) => false,
            ("SimpleIdent" | "ColumnName", ["Identifier", "'.'", "Identifier", "'.'", "Identifier"]) | ("Field", ["Identifier", "'.'", "Identifier", "'.'", "'*'"]) => true,
            ("TableAsName" | "TableAsNameOptDelete", _) => {
                out.aliases.extend(c.last().filter(|&&a| kind(a) == "Identifier").map(|&a| unquote(tree.slice(a))));
                continue;
            }
            _ => continue,
        };
        let table = unquote(tree.slice(c[2]));
        if with_queries.iter().any(|w| may_match(w, &table)) || tree.slice(c[2]).eq_ignore_ascii_case("dual") {
            continue;
        }
        let prefix = Prefix { database: unquote(tree.slice(c[0])), table, start: tree.node(c[0]).start as usize, end: tree.node(c[1]).end as usize };
        if column {
            out.columns.push(prefix);
        } else {
            out.tables.push(prefix);
        }
    }
    out
}

/// The text the engine reads the statement by: `sql` with each prefix that names the session's
/// database written over with spaces, so that `app.users` reads as `users`, the same table, whose
/// keys, labels and columns the engine reads by its name in the session's database. The text keeps
/// its length, so every offset into it points where it did. A prefix stays where the statement
/// also names a table of that name in another database, which it alone tells apart; and in a
/// column reference or a wildcard, where anything in the statement has an alias named like the
/// table, which `t.c` would reach where `app.t.c` reaches only the session's table; and where the
/// prefix holds a character past ASCII, whose spaces would move the columns the parameters are
/// placed by. A line break in a prefix stays, so the lines do not move either. Where the text would then not read as the same tokens but
/// the prefixes', it is read as written: a reserved word does not read as a table's name alone
/// (`app.order`), and a prefix after `-` would start a line comment (`1--app.t.c`). The statement
/// the server prepares and the app runs keeps its prefixes: the app may connect with another
/// database as its own.
pub(crate) fn within_own_database(sql: &str, prefixes: &Prefixes, current: &Current, options: syntax::mysql::Options) -> String {
    let all = || prefixes.tables.iter().chain(&prefixes.columns);
    let elsewhere = |table: &str| all().any(|q| !current.is(&q.database) && may_match(&q.table, table));
    let aliased = |table: &str| prefixes.aliases.iter().any(|a| may_match(a, table));
    let plain = |p: &Prefix| sql[p.start..p.end].is_ascii();
    let read = prefixes.tables.iter().filter(|p| current.is(&p.database) && !elsewhere(&p.table));
    let referred = prefixes.columns.iter().filter(|p| current.is(&p.database) && !elsewhere(&p.table) && !aliased(&p.table));
    let blanked: Vec<&Prefix> = read.chain(referred).filter(|p| plain(p)).collect();
    if blanked.is_empty() {
        return sql.to_string();
    }
    let mut out = sql.to_string();
    for p in &blanked {
        let mask: String = sql[p.start..p.end].chars().map(|c| if c == '\n' || c == '\r' { c } else { ' ' }).collect();
        out.replace_range(p.start..p.end, &mask);
    }
    // The text of each token a text reads as, but those that start in a blanked prefix.
    let tokens = |text: &str, skipped: &[&Prefix]| -> Option<Vec<String>> {
        let tree = syntax::mysql::parse_tree_with(text, options);
        let starts_in = |at: usize| skipped.iter().any(|p| (p.start..p.end).contains(&at));
        tree.errors.is_empty().then(|| tree.leaves().map(|id| tree.node(id)).filter(|n| n.start < n.end && !starts_in(n.start as usize)).map(|n| text[n.start as usize..n.end as usize].to_string()).collect())
    };
    match (tokens(sql, &blanked), tokens(&out, &[])) {
        (Some(written), Some(read)) if written == read => out,
        _ => sql.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_named_with_the_session_database_reads_as_its_bare_name() {
        let options = syntax::mysql::Options::default();
        let app = Current { name: "app".into(), folds: false };
        let read = |sql: &str, current: &Current| within_own_database(sql, &database_prefixes(sql, options), current, options);
        assert_eq!(read("select id from app.users where id = ?", &app), "select id from     users where id = ?");
        assert_eq!(read("select `app`.`users`.id, app.users.* from `app`.`users`", &app), "select       `users`.id,     users.* from       `users`");
        assert_eq!(read("update app.users set name = ? where app.users.id = ?", &app), "update     users set name = ? where     users.id = ?");
        assert_eq!(read("insert into app.users (id) values (?)", &app), "insert into     users (id) values (?)");
        assert_eq!(read("delete from app.users where id = ?", &app), "delete from     users where id = ?");
        assert_eq!(read("delete from app.posts using app.posts where app.posts.id = ?", &app), "delete from     posts using     posts where     posts.id = ?");
        // Another database's table, and a stored function of the session's, keep their names.
        assert_eq!(read("select app.count(id) from other.users", &app), "select app.count(id) from other.users");
        // A table of that name in another database: the prefix is what tells the two apart.
        assert_eq!(read("select app.items.kind from items cross join other.items", &app), "select app.items.kind from items cross join other.items");
        assert_eq!(read("select app.items.kind from app.items join other.users on true", &app), "select     items.kind from     items join other.users on true");
        // An alias named like the table, here another database's: `users.name` would reach it,
        // where `app.users.name` reaches only the session's table.
        assert_eq!(read("select (select count(app.users.name) from other.e as users) as c from app.users", &app), "select (select count(app.users.name) from other.e as users) as c from     users");
        // `dual` alone is no table, and a reserved word alone does not read as one.
        assert_eq!(read("select 1 as x from app.dual", &app), "select 1 as x from app.dual");
        assert_eq!(read("select app.order.v from app.order", &app), "select app.order.v from app.order");
        // A prefix after `-`, as spaces, would start a line comment.
        assert_eq!(read("select 1--app.users.id as x from app.users", &app), "select 1--app.users.id as x from app.users");
        // A prefix past ASCII stays, which the parameters' columns are placed by; one across a line
        // keeps its line break.
        assert_eq!(read("insert into 库.t(a, b) values (?, ?)", &Current { name: "库".into(), folds: false }), "insert into 库.t(a, b) values (?, ?)");
        assert_eq!(read("select app\n.users.id from app\n.users", &app), "select    \n users.id from    \n users");
        // A WITH query named like the table: the prefix is what reads the table.
        assert_eq!(read("with users as (select 1 as id) select u.id from app.users u", &app), "with users as (select 1 as id) select u.id from app.users u");
        // Case: kept where the server compares names by case, folded where it does not.
        assert_eq!(read("select id from App.users", &app), "select id from App.users");
        assert_eq!(read("select id from App.users", &Current { name: "app".into(), folds: true }), "select id from     users");
        // Where the session has no database, or the server did not answer, nothing is read otherwise.
        assert_eq!(Current::of(&[vec![serde_json::Value::Null, serde_json::json!(0)]]), None);
        assert_eq!(Current::of(&[]), None);
        assert_eq!(Current::of(&[vec![serde_json::json!("app"), serde_json::json!("2")]]), Some(Current { name: "app".into(), folds: true }));
    }

    #[test]
    fn a_name_reaches_what_it_reaches_whether_the_server_keeps_case_or_folds_it() {
        assert_eq!(item(["A", "b"], "a"), Some(0));
        assert_eq!(item(["A", "b"], "A"), Some(0));
        assert_eq!(item(["A", "a"], "A"), None);
        assert_eq!(item(["d", "d"], "d"), None);
        assert_eq!(item(["A"], "c"), None);
        assert_eq!(with_query(["c", "C"], "C"), Reads::With(1));
        assert_eq!(with_query(["C", "c"], "C"), Reads::Unknown);
        assert_eq!(with_query(["C"], "c"), Reads::Unknown);
        assert_eq!(with_query(["C"], "d"), Reads::Table);
        // A server that folds names folds `Ä` to `ä`, and `İ` to `i`.
        assert_eq!(item(["Ä", "ä"], "ä"), None);
        assert_eq!(item(["Ä", "b"], "ä"), Some(0));
        assert_eq!(item(["İd", "id"], "id"), None);
        assert_eq!(item(["Äb", "ä"], "ä"), Some(1));
        assert_eq!(with_query(["Ä"], "ä"), Reads::Unknown);
        assert_eq!(with_query(["Ä"], "Ä"), Reads::With(0));
        assert!(may_match("straße", "STRAßE"));
        assert!(!may_match("ä", "äb"));
        assert!(may_match("\u{212A}ey", "key"));
        assert!(!may_match("ä", "a"));
        // A name takes the one name its own rows came back under, and none where it has none.
        let answers = Answers([("Users".to_string(), vec!["users".to_string()]), ("users".to_string(), vec!["users".to_string()]), ("t".to_string(), Vec::new())].into_iter().collect());
        assert_eq!(answers.name("Users"), Some("users"));
        assert_eq!(answers.name("users"), Some("users"));
        assert_eq!(answers.name("t"), None);
        assert_eq!(answers.name("USERS"), None);
    }
}
