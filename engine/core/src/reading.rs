//! What Reylo reads off a statement's tokens, the same in every dialect, from the lossless syntax tree of its database's grammar: each token's class, how a name is compared, and the names a query's select list or RETURNING gives its columns. The language server reads them (`engine/cli/src/lsp/reading.rs`), and so does every analysis, for where the statement writes each column's name ([`places`]).

use syntax::{Dialect, Tree};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Word,
    Quoted,
    String,
    Number,
    Variable,
    Punct,
}

#[derive(Clone, Copy, Debug)]
pub struct Tok<'s> {
    pub text: &'s str,
    pub start: u32,
    pub end: u32,
    pub class: Class,
}

impl Tok<'_> {
    pub fn is(&self, word: &str) -> bool {
        self.class == Class::Word && self.text.eq_ignore_ascii_case(word)
    }

    pub fn is_any(&self, words: &[&str]) -> bool {
        self.class == Class::Word && words.iter().any(|w| self.text.eq_ignore_ascii_case(w))
    }

    pub fn is_punct(&self, p: &str) -> bool {
        self.class == Class::Punct && self.text == p
    }

    pub fn is_name(&self) -> bool {
        matches!(self.class, Class::Word | Class::Quoted)
    }

    /// Whether it is a plain string, `'…'` or `"…"`, which SQLite and MySQL take as a name after AS.
    fn alias_string(&self) -> bool {
        self.class == Class::String && matches!(self.text.as_bytes().first(), Some(b'\'' | b'"'))
    }

    pub fn at(&self) -> (u32, u32) {
        (self.start, self.end)
    }

    /// The name it spells, without its quotes, as a quoted name or a plain string a name is written as (`as 'total'` on SQLite and MySQL). One still being typed has no closing quote.
    pub fn name(&self) -> String {
        if self.class != Class::Quoted && !self.alias_string() {
            return self.text.to_string();
        }
        let open = self.text.as_bytes()[0];
        let close = if open == b'[' { b']' } else { open };
        let inner = &self.text[1..];
        let inner = if inner.as_bytes().last() == Some(&close) { &inner[..inner.len() - 1] } else { inner };
        let close = close as char;
        inner.replace(&format!("{close}{close}"), &close.to_string())
    }
}

/// A name in `dialect`'s case folding: Postgres and SQLite fold ASCII alone, and ClickHouse folds nothing.
fn folded(dialect: Dialect, name: &str) -> String {
    match dialect {
        Dialect::Postgres | Dialect::Sqlite => name.to_ascii_lowercase(),
        Dialect::ClickHouse => name.to_string(),
        _ => name.to_lowercase(),
    }
}

/// How `dialect` compares a name as written: Postgres folds what isn't quoted to lower case and keeps what is; ClickHouse compares every name as it is written; the others compare without case.
pub fn key(dialect: Dialect, t: &Tok<'_>) -> String {
    if dialect == Dialect::Postgres && t.class == Class::Quoted {
        t.name()
    } else {
        folded(dialect, &t.name())
    }
}

/// How `dialect` compares a name as its catalog holds it.
pub fn catalog_key(dialect: Dialect, name: &str) -> String {
    if dialect == Dialect::Postgres {
        name.to_string()
    } else {
        folded(dialect, name)
    }
}

/// A column read off a query's text, with its name as `dialect` compares it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub name: String,
    pub key: String,
}

pub fn named(dialect: Dialect, t: &Tok<'_>) -> Named {
    Named { name: t.name(), key: key(dialect, t) }
}

/// Words that are never a column's bare name.
pub const RESERVED: &[&str] = &[
    "ALL", "AND", "AS", "ASC", "BETWEEN", "BY", "CASE", "CROSS", "DELETE", "DESC", "DISTINCT", "ELSE", "END", "EXCEPT", "EXISTS", "FALSE", "FROM", "FULL", "GROUP", "HAVING", "IN", "INNER", "INSERT", "INTERSECT", "INTO", "IS", "JOIN", "LEFT", "LIKE", "LIMIT", "NATURAL", "NOT", "NULL", "OFFSET", "ON", "OR", "ORDER", "OUTER", "RETURNING", "RIGHT", "SELECT", "SET", "THEN", "TRUE", "UNION", "UPDATE", "USING", "VALUES", "WHEN", "WHERE", "WITH",
];

fn class_of(dialect: Dialect, text: &str) -> Class {
    let b = text.as_bytes();
    let next = b.get(1).copied().unwrap_or(0);
    let names = next.is_ascii_alphanumeric() || next == b'_' || next >= 0x80;
    match b[0] {
        b'\'' => Class::String,
        // `$$ … $$` and `$tag$ … $tag$`.
        b'$' if text.len() >= 2 && text.ends_with('$') && text[1..].contains('$') => Class::String,
        b'"' if dialect == Dialect::Mysql => Class::String,
        b'"' | b'`' => Class::Quoted,
        b'[' if matches!(dialect, Dialect::Sqlite | Dialect::SqlServer) && text.len() >= 2 => Class::Quoted,
        b'0'..=b'9' => Class::Number,
        b'.' if next.is_ascii_digit() => Class::Number,
        // On Postgres `?` and `@>` are operators.
        b'?' if dialect != Dialect::Postgres => Class::Variable,
        b'@' if names || next == b'@' || next == b'\'' || next == b'"' || next == b'`' => Class::Variable,
        b':' | b'$' if names => Class::Variable,
        b'#' if dialect == Dialect::SqlServer => Class::Word,
        c if c.is_ascii_alphabetic() || c == b'_' || c >= 0x80 => {
            if text.contains('\'') {
                Class::String
            } else {
                Class::Word
            }
        }
        _ => Class::Punct,
    }
}

/// `text` with each of Reylo's `:name` placeholders written as a parameter Postgres's grammar reads, `$0…1`, in the same bytes, so that a tree of it holds every offset of the text. Every other dialect's grammar, or reading, takes them as written.
pub fn for_grammar(dialect: Dialect, text: &str) -> std::borrow::Cow<'_, str> {
    if dialect != Dialect::Postgres {
        return text.into();
    }
    let Ok(lexed) = crate::lex::lex(text, crate::dialect::Dialect::Postgres) else { return text.into() };
    let mut out = text.as_bytes().to_vec();
    let mut changed = false;
    for p in &lexed.placeholders {
        let span = &text.as_bytes()[p.start..p.end];
        if span.first() == Some(&b':') && span.len() >= 2 {
            out[p.start] = b'$';
            out[p.start + 1..p.end].fill(b'0');
            out[p.end - 1] = b'1';
            changed = true;
        }
    }
    match (changed, String::from_utf8(out)) {
        (true, Ok(written)) => written.into(),
        _ => text.into(),
    }
}

/// The tokens of `tree`, spelled as `text` writes them, leaving out a statement end nothing wrote. `tree` is of `text`, or of [`for_grammar`]'s copy of it.
pub fn tokens<'s>(dialect: Dialect, tree: &Tree<'_>, text: &'s str) -> Vec<Tok<'s>> {
    tree.leaves()
        .filter_map(|id| {
            let n = tree.node(id);
            (n.end > n.start).then(|| {
                let text = &text[n.start as usize..n.end as usize];
                Tok { text, start: n.start, end: n.end, class: class_of(dialect, text) }
            })
        })
        .collect()
}

/// The names a query's RETURNING or select list gives its columns. An item with no name of its own, a `*` among them, adds none.
pub fn output_names(dialect: Dialect, toks: &[Tok<'_>]) -> Vec<Named> {
    let Some((from, to)) = returning_list(toks).or_else(|| select_list(toks)) else { return Vec::new() };
    items(toks, from, to).into_iter().filter_map(|(a, b)| item_name(&toks[a..b]).map(|t| named(dialect, t))).collect()
}

/// The token that names a select list item's column: its alias, or the column it reads, cast or not.
fn item_name<'t, 's>(item: &'t [Tok<'s>]) -> Option<&'t Tok<'s>> {
    let usable = |t: &&Tok<'_>| t.is_name() && !t.is_any(RESERVED);
    if let [.., word, alias] = item {
        if word.is("AS") {
            return Some(alias).filter(|t| usable(t) || t.alias_string());
        }
    }
    let cast = item.iter().position(|t| t.is_punct("::")).unwrap_or(item.len());
    let after_cast = item.get(cast + 1..).unwrap_or(&[]);
    // A column, cast or not: what follows `::` is a type alone, whose name, parentheses and brackets are all it holds.
    if after_cast.iter().all(|t| t.is_name() || t.class == Class::Number || ["::", ".", "(", ")", "[", "]", ","].iter().any(|p| t.is_punct(p))) {
        // `id::text label`: a name after the type is its alias, unless it's the last word of a type of several.
        if let [.., before, alias] = after_cast {
            if alias.is_name() && (before.is_name() || before.is_punct(")") || before.is_punct("]")) && !alias.is_any(TYPE_ENDINGS) && !before.is("COLLATE") {
                return Some(alias).filter(usable);
            }
        }
        match &item[..cast] {
            [one] => return Some(one).filter(usable),
            [q, dot, one] if q.is_name() && dot.is_punct(".") => return Some(one).filter(usable),
            _ => {}
        }
    }
    // `count(*) total`: a name right after a value is its alias, but not a collation's name, nor the
    // unit of a literal such as `interval '1' day`.
    let [.., before, alias] = item else { return None };
    if before.is("COLLATE") || (before.class == Class::String && alias.is_any(TYPE_ENDINGS)) {
        return None;
    }
    let after_value = before.is_punct(")") || matches!(before.class, Class::Number | Class::String | Class::Quoted) || before.is("END") || (before.class == Class::Word && !before.is_any(RESERVED));
    Some(alias).filter(usable).filter(|_| after_value)
}

/// The words that end a type of several words, as `double precision` does.
const TYPE_ENDINGS: &[&str] = &["VARYING", "PRECISION", "ZONE", "YEAR", "MONTH", "DAY", "HOUR", "MINUTE", "SECOND"];

/// Where the RETURNING list of the statement in `toks` runs, at its own level.
fn returning_list(toks: &[Tok<'_>]) -> Option<(usize, usize)> {
    let mut depth = 0;
    for (i, t) in toks.iter().enumerate() {
        if t.is_punct("(") {
            depth += 1;
        } else if t.is_punct(")") {
            depth -= 1;
        } else if depth == 0 && t.is("RETURNING") {
            return Some((i + 1, toks.len()));
        }
    }
    None
}

/// Where the select list of the query in `toks` runs, at its own level.
pub fn select_list(toks: &[Tok<'_>]) -> Option<(usize, usize)> {
    let mut depth = 0;
    let mut start = None;
    for (i, t) in toks.iter().enumerate() {
        // A query that opens in parentheses, or with TABLE or VALUES, past any WITH queries, is the
        // first arm of a set operation: the SELECT after it is a later arm's, whose names are not the
        // result's.
        let opens = i == 0 || toks[i - 1].is_punct(")");
        if depth == 0 && start.is_none() && opens && (t.is_punct("(") || t.is("TABLE") || t.is("VALUES")) {
            return None;
        }
        if t.is_punct("(") {
            depth += 1;
        } else if t.is_punct(")") {
            depth -= 1;
        } else if depth == 0 {
            match start {
                None if t.is("SELECT") => {
                    let mut at = i + 1;
                    while toks.get(at).is_some_and(|n| n.is("DISTINCT") || n.is("ALL")) {
                        at += 1;
                    }
                    // SQL Server's `TOP 10` or `TOP (n)`, with its PERCENT and WITH TIES.
                    if toks.get(at).is_some_and(|n| n.is("TOP")) && toks.get(at + 1).is_some_and(|n| n.class == Class::Number || n.is_punct("(")) {
                        at += 2;
                        if toks[at - 1].is_punct("(") {
                            let mut open = 1;
                            while let Some(n) = toks.get(at).filter(|_| open > 0) {
                                open += i32::from(n.is_punct("(")) - i32::from(n.is_punct(")"));
                                at += 1;
                            }
                        }
                        at += usize::from(toks.get(at).is_some_and(|n| n.is("PERCENT")));
                        if toks.get(at).is_some_and(|n| n.is("WITH")) && toks.get(at + 1).is_some_and(|n| n.is("TIES")) {
                            at += 2;
                        }
                    }
                    start = Some(at);
                }
                Some(s) if t.is_any(&["FROM", "WHERE", "GROUP", "HAVING", "ORDER", "LIMIT", "UNION", "INTERSECT", "EXCEPT", "WINDOW", "INTO", "FETCH", "OFFSET"]) => return Some((s, i)),
                _ => {}
            }
        }
    }
    start.map(|s| (s, toks.len()))
}

/// The comma-separated items of `toks[from..to]`, at its own level: outside parentheses, an array's brackets and a map's braces.
pub fn items(toks: &[Tok<'_>], from: usize, to: usize) -> Vec<(usize, usize)> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0, from);
    for (i, t) in toks.iter().enumerate().take(to).skip(from) {
        if t.is_punct("(") || t.is_punct("[") || t.is_punct("{") {
            depth += 1;
        } else if t.is_punct(")") || t.is_punct("]") || t.is_punct("}") {
            depth -= 1;
        } else if depth == 0 && t.is_punct(",") {
            out.push((start, i));
            start = i + 1;
        }
    }
    if start < to {
        out.push((start, to));
    }
    out
}

/// Which column of the statement's result the token at `at` writes, where no `*` before it moves the count: the name of its select list item ([`item_name`]), or the column an item reads as it is under an alias (`u.name` in `u.name as id`).
pub fn output_column(toks: &[Tok<'_>], at: usize) -> Option<usize> {
    let (from, to) = select_list(toks)?;
    let list = items(toks, from, to);
    let k = list.iter().position(|(a, b)| (*a..*b).contains(&at))?;
    if list[..k].iter().any(|(a, b)| is_star(&toks[*a..*b])) {
        return None;
    }
    let item = &toks[list[k].0..list[k].1];
    let reference = match item {
        [.., as_word, _] if as_word.is("AS") => &item[..item.len() - 2],
        _ => item,
    };
    let plain = match reference {
        [one] => one.is_name(),
        [q, dot, one] => q.is_name() && dot.is_punct(".") && one.is_name(),
        _ => false,
    };
    let here = |t: &Tok<'_>| t.start == toks[at].start;
    (item_name(item).is_some_and(here) || (plain && reference.last().is_some_and(here))).then_some(k)
}

/// Whether a select list item is a `*`, or a source's `t.*`.
fn is_star(item: &[Tok<'_>]) -> bool {
    match item {
        [star] => star.is_punct("*"),
        [.., dot, star] => dot.is_punct(".") && star.is_punct("*"),
        _ => false,
    }
}

/// The grammar of `dialect`'s statements.
pub fn grammar(dialect: crate::dialect::Dialect) -> Dialect {
    match dialect {
        crate::dialect::Dialect::Postgres => Dialect::Postgres,
        crate::dialect::Dialect::Sqlite => Dialect::Sqlite,
        crate::dialect::Dialect::Mysql => Dialect::Mysql,
        crate::dialect::Dialect::Clickhouse => Dialect::ClickHouse,
        crate::dialect::Dialect::Sqlserver => Dialect::SqlServer,
    }
}

/// Where the statement `sql` writes the name of each of its result's columns, `names`, as the language
/// server reads its select list or RETURNING ([`item_name`]), so that an editor can take a row's key
/// to it. A MySQL statement is read in its session's `mode` where the analysis names one. A statement that writes takes its result from its RETURNING alone. Each column of an item
/// before the first `*` is placed from the left, and each after the last from the right; a column
/// whose item has no name of its own has none, and neither has one whose name there is not the
/// column's as the database compares names, so no place is ever another column's.
pub fn places(sql: &str, dialect: crate::dialect::Dialect, names: &[&str], mode: Option<&crate::lex::MysqlText>) -> Vec<Option<crate::api::Place>> {
    let dialect = grammar(dialect);
    let mut out = vec![None; names.len()];
    let written = for_grammar(dialect, sql);
    let tree = match mode {
        Some(m) if dialect == Dialect::Mysql => syntax::mysql::parse_tree_with(&written, syntax::mysql::Options { backslash_escapes: m.backslash_escapes, ansi_quotes: m.ansi_quotes, ..Default::default() }),
        _ => syntax::parse(dialect, &written),
    };
    let toks = tokens(dialect, &tree, sql);
    // The one statement of a batch that gives rows (SQL Server's `declare …; select …`), where one
    // alone does.
    let mut results = toks.split(|t| t.is_punct(";")).filter_map(|statement| Some((statement, result_list(statement)?)));
    let (Some((toks, (from, to))), None) = (results.next(), results.next()) else { return out };
    let list = items(toks, from, to);
    let stars = list.iter().filter(|(a, b)| is_star(&toks[*a..*b])).count();
    if (stars == 0 && list.len() != names.len()) || list.len() - stars > names.len() {
        return out;
    }
    let first = list.iter().position(|(a, b)| is_star(&toks[*a..*b])).unwrap_or(list.len());
    let last = list.iter().rposition(|(a, b)| is_star(&toks[*a..*b])).map_or(list.len(), |k| k + 1);
    let placed = (0..first).map(|k| (k, k)).chain((last..list.len()).map(|k| (k, names.len() - (list.len() - k))));
    for (item, column) in placed {
        let (a, b) = list[item];
        let Some(name) = item_name(&toks[a..b]) else { continue };
        if key(dialect, name) == catalog_key(dialect, names[column]) {
            out[column] = Some(crate::api::Place { at: (name.start as usize, name.end as usize) });
        }
    }
    out
}

/// Where the list of the rows the statement in `toks` gives runs: its RETURNING, or the select list
/// of a statement that doesn't write, unless it ends at INTO, which gives no rows.
/// None where a SELECT of its own level that no set operation joins follows (SQL Server's `if … select
/// … else select …`), whose result is either.
fn result_list(toks: &[Tok<'_>]) -> Option<(usize, usize)> {
    if selects(toks) > 1 {
        return None;
    }
    returning_list(toks).or_else(|| select_list(toks).filter(|&(_, to)| !writes(toks) && !toks.get(to).is_some_and(|t| t.is("INTO"))))
}

/// How many SELECTs at the statement's own level start a query, rather than a set operation's arm.
fn selects(toks: &[Tok<'_>]) -> usize {
    let mut depth = 0;
    let mut count = 0;
    for (i, t) in toks.iter().enumerate() {
        if t.is_punct("(") {
            depth += 1;
        } else if t.is_punct(")") {
            depth -= 1;
        } else if depth == 0 && t.is("SELECT") {
            let joined = toks[..i].iter().rev().find(|p| !p.is_any(&["ALL", "DISTINCT"]) && !p.is_punct(")")).is_some_and(|p| p.is_any(&["UNION", "INTERSECT", "EXCEPT", "MINUS"]));
            count += usize::from(!joined);
        }
    }
    count
}

/// Whether the statement in `toks` writes: its first verb, past its WITH queries, isn't SELECT.
fn writes(toks: &[Tok<'_>]) -> bool {
    let mut depth = 0;
    for t in toks {
        if t.is_punct("(") {
            depth += 1;
        } else if t.is_punct(")") {
            depth -= 1;
        } else if depth == 0 && t.is_any(&["SELECT", "INSERT", "UPDATE", "DELETE", "MERGE", "REPLACE", "UPSERT"]) {
            return !t.is("SELECT");
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialect::Dialect as Db;

    /// The text at each place `places` finds, by column.
    fn placed(dialect: Db, sql: &str, names: &[&str]) -> Vec<Option<String>> {
        places(sql, dialect, names, None).into_iter().map(|p| p.map(|p| sql[p.at.0..p.at.1].to_string())).collect()
    }

    fn some(texts: &[Option<&str>]) -> Vec<Option<String>> {
        texts.iter().map(|t| t.map(str::to_string)).collect()
    }

    #[test]
    fn a_name_is_compared_as_its_database_compares_it() {
        // ClickHouse's names are as written, MySQL's without case, and Postgres's catalog holds each already folded.
        assert_eq!(catalog_key(Dialect::ClickHouse, "Users"), "Users");
        assert_eq!(catalog_key(Dialect::Mysql, "Users"), "users");
        assert_eq!(catalog_key(Dialect::Postgres, "Users"), "Users");
    }

    #[test]
    fn folds_names_as_the_dialect_does() {
        let sql = "\"USERS\" USERS";
        let tree = syntax::parse(Dialect::Postgres, sql);
        let toks = tokens(Dialect::Postgres, &tree, sql);
        assert_eq!((key(Dialect::Postgres, &toks[0]), key(Dialect::Postgres, &toks[1])), ("USERS".to_string(), "users".to_string()));
    }

    #[test]
    fn a_quoted_name_still_being_typed_reads_whole() {
        for (text, name) in [("\"é", "é"), ("\"users", "users"), ("\"a\"\"b\"", "a\"b"), ("\"", "")] {
            assert_eq!(Tok { text, start: 0, end: text.len() as u32, class: Class::Quoted }.name(), name);
        }
    }

    #[test]
    fn finds_the_result_column_a_token_writes() {
        let sql = "select u.name as id, u.id as other, p.body, 1 + x from users u";
        let tree = syntax::parse(Dialect::Postgres, sql);
        let toks = tokens(Dialect::Postgres, &tree, sql);
        let at = |w: &str| toks.iter().position(|t| t.text == w).unwrap();
        assert_eq!(output_column(&toks, at("other")), Some(1));
        // The column an aliased item reads writes that column too.
        assert_eq!(output_column(&toks, at("name")), Some(0));
        assert_eq!(output_column(&toks, at("body")), Some(2));
        assert_eq!(output_column(&toks, at("x")), None);
        assert_eq!(output_column(&toks, at("users")), None);
    }

    #[test]
    fn writes_placeholders_for_the_grammar_in_the_same_bytes() {
        let sql = "select :id, :name::text, ':no', a::int";
        let written = for_grammar(Dialect::Postgres, sql);
        assert_eq!(written, "select $01, $0001::text, ':no', a::int");
        assert!(syntax::parse(Dialect::Postgres, &written).errors.is_empty());
        assert_eq!(for_grammar(Dialect::Sqlite, sql), sql);
    }

    #[test]
    fn places_each_columns_name_in_every_dialect() {
        // Postgres: a column read as it is, an alias with AS, without it, and after a cast; an
        // expression with no name has no place, and a name the server folded is still its own.
        let sql = "-- every user\nselect u.email, u.name as \"Full\", count(*) total, id::text label, 1 + 2, Kind from users u where id = :id;\n";
        assert_eq!(placed(Db::Postgres, sql, &["email", "Full", "total", "label", "?column?", "kind"]), some(&[Some("email"), Some("\"Full\""), Some("total"), Some("label"), None, Some("Kind")]));
        assert_eq!(placed(Db::Mysql, "select u.email, count(*) as total, `full name` from users u where u.id = ?", &["email", "total", "full name"]), some(&[Some("email"), Some("total"), Some("`full name`")]));
        // Reylo's own syntax is read as the file writes it, wherever it is expanded later.
        assert_eq!(placed(Db::Sqlite, "select :n::int as num, title as heading from posts", &["num", "heading"]), some(&[Some("num"), Some("heading")]));
        assert_eq!(placed(Db::Sqlite, "select title as heading, count(*) as total, min(title)\nfrom posts\ngroup by heading\norder by total desc, heading\n", &["heading", "total", "min(title)"]), some(&[Some("heading"), Some("total"), None]));
        // ClickHouse compares names as they are written.
        assert_eq!(placed(Db::Clickhouse, "SELECT id, name AS Name, ID FROM t WHERE id = {id:UInt32}", &["id", "Name", "id"]), some(&[Some("id"), Some("Name"), None]));
        assert_eq!(placed(Db::Sqlserver, "select top (10) with ties u.email, count(*) as total from users u order by total", &["email", "total"]), some(&[Some("email"), Some("total")]));
    }

    #[test]
    fn places_only_what_lines_up_with_the_result() {
        // Columns before a `*` count from the left, and after the last one from the right.
        assert_eq!(placed(Db::Postgres, "select u.id, *, p.title as heading from users u, posts p", &["id", "a", "b", "heading"]), some(&[Some("id"), None, None, Some("heading")]));
        // A name that isn't the column's, as SQLite names `rowid` after its key, has none.
        assert_eq!(placed(Db::Sqlite, "select u.rowid from users u", &["id"]), some(&[None]));
        // A list of another length than the result has none.
        assert_eq!(placed(Db::Postgres, "select a, b from t", &["a"]), some(&[None]));
        // A set operation's names are its first arm's, and a WITH query's list is not the result's.
        assert_eq!(placed(Db::Postgres, "with c as (select 1 as one) select one as uno from c union select 2 order by uno", &["uno"]), some(&[Some("uno")]));
        // A statement that writes gives its RETURNING, never the list of the rows it writes.
        assert_eq!(placed(Db::Postgres, "insert into t (a) select a from s returning id as k", &["k"]), some(&[Some("k")]));
        assert_eq!(placed(Db::Sqlserver, "insert into t (a) output inserted.a select a from s", &["a"]), some(&[None]));
        // A first arm in parentheses names the result, so a later arm's list has no place.
        assert_eq!(placed(Db::Postgres, "(select id from users limit 1) union all select id from admins", &["id"]), some(&[None]));
        assert_eq!(placed(Db::Postgres, "with c as (select 1 as id) (select id from c) union select id from c", &["id"]), some(&[None]));
        assert_eq!(placed(Db::Postgres, "values (1) union select id from t", &["column1"]), some(&[None]));
        // An array's or a map's commas are inside one item.
        assert_eq!(placed(Db::Postgres, "select array[a, b] as tags, c from t", &["tags", "c"]), some(&[Some("tags"), Some("c")]));
        assert_eq!(placed(Db::Clickhouse, "SELECT [1, 2] AS arr, map('k', 1) AS m, {'a': 1, 'b': 2} AS n", &["arr", "m", "n"]), some(&[Some("arr"), Some("m"), Some("n")]));
        // A collation's name and a literal's unit are no alias.
        assert_eq!(placed(Db::Postgres, "select a collate \"C\", interval '1' day from t", &["a", "interval"]), some(&[None, None]));
        // A batch's one statement that gives rows is the result, and a SELECT … INTO gives none.
        assert_eq!(placed(Db::Sqlserver, "declare @since date = '2026-01-01'; set nocount on; select id, total from orders where placed_at > @since", &["id", "total"]), some(&[Some("id"), Some("total")]));
        assert_eq!(places("select a into #t from x; select a from #t", Db::Sqlserver, &["a"], None)[0].as_ref().map(|p| p.at.0), Some("select a into #t from x; select a from #t".rfind("a from").unwrap()));
        assert_eq!(placed(Db::Sqlserver, "select a into #t from x select a from #t", &["a"]), some(&[None]));
        assert_eq!(placed(Db::Sqlserver, "select a from t; select a from u", &["a"]), some(&[None]));
        assert_eq!(placed(Db::Sqlserver, "declare @f bit = 1; if @f = 1 select id from posts else select id from archived_posts", &["id"]), some(&[None]));
        assert_eq!(placed(Db::Postgres, "select id from a union all select id from b intersect select id from c", &["id"]), some(&[Some("id")]));
        // SQLite and MySQL take a string as a name after AS.
        assert_eq!(placed(Db::Sqlite, "select 1 as 'total', 2 as \"Two\"", &["total", "Two"]), some(&[Some("'total'"), Some("\"Two\"")]));
        assert_eq!(placed(Db::Mysql, "select 1 as 'total', 2 as \"two\"", &["total", "two"]), some(&[Some("'total'"), Some("\"two\"")]));
    }

    #[test]
    fn reads_a_mysql_statement_in_its_sessions_mode() {
        use crate::lex::MysqlText;
        // Without backslash escapes, the first string ends at its backslash, and `as path` inside the
        // second string is no alias.
        let sql = "select 'C:\\' as path, ' as path, x' as z from t";
        let mode = MysqlText { backslash_escapes: false, ansi_quotes: false };
        let at: Vec<_> = places(sql, Db::Mysql, &["path", "z"], Some(&mode)).into_iter().map(|p| p.map(|p| p.at.0)).collect();
        assert_eq!(at, [Some(sql.find("as path").unwrap() + 3), Some(sql.find("as z").unwrap() + 3)]);
    }
}
