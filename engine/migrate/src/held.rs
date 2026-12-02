//! What a shadow is sent, one statement at a time, as its server reads it. A shadow is a scratch
//! database on the target's own server, so [`crate::sql::unreplayable`] refuses a file with a statement
//! that reaches past it; but [`crate::sql::split_statements`] says where a statement ends by its words,
//! and one it takes into the statement before it (what follows a procedure with a `case`, a table called
//! `event` with a column `begin`, a string another `sql_mode` ends elsewhere) is neither checked nor
//! seen, and runs. Here MySQL itself says where each ends, and Postgres's and SQLite's own grammars do,
//! and each is held to the same check before a shadow runs it. What a database is migrated by is sent
//! as it was.

use crate::db::{Db, SHADOW_PREFIX};
use crate::{Dialect, Error};
use std::collections::BTreeMap;
use std::sync::Mutex;
use syntax::mysql::Options;

/// What to do about a statement a shadow can't run, where a database already ran it.
pub(crate) const AGAIN: &str = "Where a database already ran it, the migrations can also start again from that database:
  mv reylo reylo-old
  reylo migrate init
  reylo migrate history push --url <each other database>";

/// What is known of each MySQL shadow's session, by the shadow's name: how it reads a text, and
/// whether a statement since may have changed that.
static SHADOWS: Mutex<BTreeMap<String, Known>> = Mutex::new(BTreeMap::new());

#[derive(Clone, Default)]
struct Known {
    session: Option<Session>,
    changed: bool,
    /// Whether the statement being sent may change the session's character set, which is read again as
    /// soon as it has run, before anything else is sent.
    charset: bool,
    /// Whether what each statement the migration prepared, by its name, may change how the session
    /// reads text: an `execute` of one that can't is followed by no query of ours, which would change
    /// what the next statement sees (`row_count()`).
    prepared: BTreeMap<String, bool>,
}

/// How a MySQL session reads a text.
#[derive(Clone, PartialEq, Eq, Default)]
struct Session {
    mode: String,
    charset: String,
    version: String,
}

/// The name of the MySQL shadow `db` is, where it is one.
fn shadow(db: &Db) -> Option<String> {
    match db {
        Db::Mysql(conn) => conn.opts().db_name().filter(|name| name.starts_with(SHADOW_PREFIX)).map(String::from),
        _ => None,
    }
}

fn known<T>(name: &str, of: impl FnOnce(&mut Known) -> T) -> T {
    of(SHADOWS.lock().expect("the shadows").entry(name.to_string()).or_default())
}

/// What to send next of `text`, which a MySQL session is about to be sent, and what is left of it: all
/// of it, but on a shadow.
pub(crate) async fn next<'t>(db: &mut Db, text: &'t str) -> Result<(&'t str, &'t str), Error> {
    let Some(name) = shadow(db) else { return Ok((text, "")) };
    let (one, rest) = first(db, &name, text).await?;
    let (last, stale) = match known(&name, |known| (known.session.clone(), known.changed)) {
        (Some(last), stale) => (last, stale),
        (None, _) => (now(db, &name).await?, false),
    };
    let tree = syntax::mysql::parse_tree_with(one, last.options());
    // Asked only where it may matter: a query of ours between two statements is one the second can see
    // (`row_count()`).
    let asked = stale || !one.is_ascii() || one.contains(['"', '\\']) || !tree.errors.is_empty() || crate::past::changes_outside(&tree) || kind(&tree) == "PreparedStmt";
    let session = if asked { now(db, &name).await? } else { last };
    let tree = syntax::mysql::parse_tree_with(one, session.options());
    hold(db, &name, &session, one, &tree).await?;
    // What a `prepare` gives `execute` to run is held as what it is, as the server reads it then.
    if kind(&tree) == "PreparedStmt" {
        if !session.charset.starts_with("utf8") {
            return Err(Error::new(format!("{}\nThe session reads text as {}, which the text it prepares is converted from, so what it runs can't be told.\n{AGAIN}", crate::sql::shown(one), session.charset)));
        }
        let source = tree.nodes.iter().find(|n| !n.leaf && n.kind != syntax::ERROR_KIND && syntax::mysql::kind_name(n.kind) == "PrepareSQL").map(|n| &one[n.start as usize..n.end as usize]);
        let prepared = match source {
            Some(source) => prepared(db, source).await,
            None => None,
        };
        let Some(prepared) = prepared else { return Err(Error::new(format!("{}\nThe text it prepares can't be read, so what it runs can't be told.\n{AGAIN}", crate::sql::shown(one)))) };
        let mut sets = true;
        if let Some(text) = prepared {
            let inner = syntax::mysql::parse_tree_with(&text, session.options());
            hold(db, &name, &session, &text, &inner).await?;
            sets = !inner.errors.is_empty() || SETS.contains(&kind(&inner));
        }
        known(&name, |known| known.prepared.insert(statement_name(one), sets));
    }
    let sets = match kind(&tree) {
        "ExecuteStmt" if tree.errors.is_empty() => known(&name, |known| known.prepared.get(&statement_name(one)).copied()).unwrap_or(true),
        other => !tree.errors.is_empty() || SETS.contains(&other),
    };
    // A routine, or a statement the grammar can't read, may prepare or drop a statement of any name.
    if !tree.errors.is_empty() || kind(&tree) == "CallStmt" {
        known(&name, |known| known.prepared.clear());
    }
    if sets {
        // A routine sets its caller's character set back when it returns.
        let charset = kind(&tree) != "CallStmt";
        known(&name, |known| {
            known.changed = true;
            known.charset = charset;
        });
    }
    Ok((one, rest))
}

/// After `one` ran on a MySQL shadow: where it may have changed the session's character set, the
/// session is read now, and one that reads text in a way the checks can't follow is refused before
/// anything else is sent to it, Reylo's own queries included.
pub(crate) async fn sent(db: &mut Db, one: &str) -> Result<(), Error> {
    let Some(name) = shadow(db) else { return Ok(()) };
    if !known(&name, |known| std::mem::take(&mut known.charset)) {
        return Ok(());
    }
    now(db, &name).await?.readable(one)
}

/// Refuses a statement that reaches past the shadow `name`, as `session` reads it.
async fn hold(db: &mut Db, name: &str, session: &Session, one: &str, tree: &syntax::Tree<'_>) -> Result<(), Error> {
    session.readable(one)?;
    let plain = session.plain(one);
    refuse(&plain, Dialect::Mysql)?;
    let named = one.is_ascii() || session.charset.starts_with("utf8");
    let why = match tree.errors.is_empty() {
        true => crate::past::refusal(db, name, one, tree, named).await,
        false => crate::past::unread(db, name, one, &plain).await,
    };
    match why {
        Some(why) => Err(Error::new(why)),
        None => Ok(()),
    }
}

/// The text `source`, a `prepare`'s literal or variable, is as the server reads it now: None where that
/// can't be read, and Some(None) where it is NULL.
async fn prepared(db: &mut Db, source: &str) -> Option<Option<String>> {
    let rows = db.rows(&format!("select concat(coalesce(charset({source}), '-'), '/', coalesce(hex(convert({source} using utf8mb4)), '-')) limit 1")).await.ok()?;
    let (charset, hex) = rows.first()?.first()?.split_once('/')?;
    if hex == "-" {
        return Some(None);
    }
    if !matches!(charset, "utf8mb4" | "utf8mb3" | "utf8" | "ascii") {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..hex.len()).step_by(2).map(|k| hex.get(k..k + 2).and_then(|pair| u8::from_str_radix(pair, 16).ok())).collect();
    String::from_utf8(bytes.filter(|_| hex.len() % 2 == 0)?).ok().map(Some)
}

/// The first statement of `text`, as the server reads it, and what is left. A `prepare` takes one
/// statement, where a query takes several, and reads it as the session does: its `sql_mode`, its
/// character set and the server's version.
async fn first<'t>(db: &mut Db, name: &str, text: &'t str) -> Result<(&'t str, &'t str), Error> {
    if !text.contains(';') {
        return Ok((text, ""));
    }
    let session = now(db, name).await?;
    session.readable(text)?;
    if let Some(split) = by_grammar(text, &session) {
        return Ok(split);
    }
    let Err(refused) = single(db, &session, text).await? else { return Ok((text, "")) };
    for (at, _) in text.match_indices(';') {
        // What follows a `;` in a line comment is comment too, so it ends no statement.
        let (one, rest) = (&text[..at], text[at + 1..].trim_start_matches(|c: char| c == ';' || c.is_ascii_whitespace()));
        if single(db, &session, one).await?.is_ok() && single(db, &session, &format!("{one} )")).await?.is_err() {
            return Ok((one, rest));
        }
    }
    Err(refused)
}

/// The session, read again where a statement may have changed it.
async fn now(db: &mut Db, name: &str) -> Result<Session, Error> {
    if let Some(session) = known(name, |known| known.session.clone().filter(|_| !known.changed)) {
        return Ok(session);
    }
    let session = Session::of(db).await?;
    known(name, |known| {
        known.session = Some(session.clone());
        known.changed = false;
    });
    Ok(session)
}

/// A shadow's session may be about to read another way.
pub(crate) fn changed(db: &Db) {
    if let Some(name) = shadow(db) {
        known(&name, |known| known.changed = true);
    }
}

/// The name a `prepare` or an `execute` gives its statement, as the server compares it: without its
/// quotes, a backtick's or (under `ANSI_QUOTES`, the only mode a name may take them in) a double
/// quote's, and in any case.
fn statement_name(one: &str) -> String {
    let t = crate::sql::tokenize(one, Dialect::Mysql);
    let Some(name) = t.get(1).map(|x| x.text.as_str()) else { return String::new() };
    let bare = ['`', '"'].into_iter().find_map(|q| Some(name.strip_prefix(q)?.strip_suffix(q)?.replace(&format!("{q}{q}"), &q.to_string())));
    bare.unwrap_or_else(|| name.to_string()).to_lowercase()
}

/// The statements that may change how a session reads the next.
const SETS: &[&str] = &["SetStmt", "CallStmt", "ExecuteStmt"];

/// The character sets a client may name in which a character's later bytes may be ASCII ones.
const WIDE: &[&str] = &["big5", "cp932", "gb18030", "gbk", "sjis"];

/// The statements whose body may hold another, which only the server ends where it ends them.
const BODIES: &[&str] = &["CreateProcedureStmt", "CreateFunctionStmt", "CreateTriggerStmt", "CreateEventStmt", "AlterEventStmt"];

/// The first statement of `text` and what is left, where the grammar reads that statement whole under
/// `session` and it holds no body: the server is then asked nothing, since a query of ours between two
/// statements changes what the second sees (`row_count()`, the warnings).
fn by_grammar<'t>(text: &'t str, session: &Session) -> Option<(&'t str, &'t str)> {
    let tree = syntax::mysql::parse_tree_with(text, session.options());
    let &(start, end) = syntax::statements(syntax::Dialect::Mysql, &tree).first()?;
    let (start, end) = (start as usize, end as usize);
    if BODIES.contains(&kind(&tree)) || tree.errors.iter().any(|e| e.start as usize <= end) || !text.get(..start)?.trim().is_empty() {
        return None;
    }
    let (one, after) = match text.get(..end)?.strip_suffix(';') {
        Some(one) => (one, text.get(end..)?),
        None => {
            let after = text.get(end..)?.trim_start();
            match after.strip_prefix(';') {
                Some(after) => (text.get(..end)?, after),
                None if after.is_empty() => return Some((text, "")),
                None => return None,
            }
        }
    };
    Some((one, after.trim_start_matches(|c: char| c == ';' || c.is_ascii_whitespace())))
}

/// A name for a prepared statement of ours that no migration's is: preparing a name a migration holds
/// would take its statement away.
fn probe_name() -> String {
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("reylo_probe_{:x}_{}_{}", nanos, std::process::id(), COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

/// Whether the server takes `text` as one statement, or why it doesn't.
async fn single(db: &mut Db, session: &Session, text: &str) -> Result<Result<(), Error>, Error> {
    let escaped = if session.on("NO_BACKSLASH_ESCAPES") { text.to_string() } else { text.replace('\\', "\\\\") };
    let name = probe_name();
    match db.exec(&format!("prepare {name} from '{}'", escaped.replace('\'', "''"))).await {
        // Nothing the migration runs later can execute it.
        Ok(()) => db.exec(&format!("deallocate prepare {name}")).await.map(Ok),
        Err(e) => match e.code.as_deref() {
            // ER_UNSUPPORTED_PS and ER_EMPTY_QUERY, of one that is whole.
            Some("1295" | "1065") => Ok(Ok(())),
            // ER_PARSE_ERROR.
            Some("1064") => Ok(Err(e)),
            // ER_MAX_PREPARED_STMT_COUNT_REACHED: the grammar's word, where it reads the text whole.
            Some("1461") => {
                let tree = syntax::mysql::parse_tree_with(text, session.options());
                let one = tree.errors.is_empty() && syntax::statements(syntax::Dialect::Mysql, &tree).len() < 2;
                Ok(if one { Ok(()) } else { Err(e) })
            }
            // It fails for its own reasons, as it would if it were sent.
            _ => Err(e),
        },
    }
}

/// The kind of a MySQL text's first statement.
fn kind(tree: &syntax::Tree<'_>) -> &'static str {
    let mut stack = vec![tree.root];
    while let Some(id) = stack.pop() {
        let n = tree.node(id);
        if n.leaf || n.kind == syntax::ERROR_KIND {
            continue;
        }
        if syntax::mysql::kind_name(n.kind) == "Statement" {
            return tree.children(id).first().map_or("", |own| syntax::mysql::kind_name(tree.node(*own).kind));
        }
        stack.extend(tree.children(id).iter().rev());
    }
    ""
}

impl Session {
    async fn of(db: &mut Db) -> Result<Session, Error> {
        // A `sql_select_limit` of none gives no row, but where the query names its own limit, and a
        // `character_set_results` of two bytes or more gives no text.
        let rows = db.rows("select concat_ws('/', version(), @@character_set_client, @@session.sql_mode) limit 1").await?;
        let said: Vec<&str> = rows.first().and_then(|row| row.first()).unwrap_or_default().split('/').collect();
        match said.as_slice() {
            [version, charset, mode] if version.starts_with(|c: char| c.is_ascii_digit()) && charset.starts_with(|c: char| c.is_ascii_lowercase()) => Ok(Session { mode: mode.to_string(), charset: charset.to_string(), version: version.to_string() }),
            _ => Err(Error::new("The shadow's session doesn't say how it reads SQL.".into())),
        }
    }

    /// Refuses a text the session reads in a way the checks can't follow: in a character set where a
    /// quote's or a backslash's byte may be part of another character, or with a comment a server older
    /// than 8.4 reads by a version of five digits and the checks by one of six.
    fn readable(&self, text: &str) -> Result<(), Error> {
        let why = if self.charset == "swe7" || WIDE.contains(&self.charset.as_str()) {
            format!("The session reads it as {}, in which the bytes of a quote or a backslash may be another character's, so what it does can't be told.", self.charset)
        } else if self.options().version < 80400 && six_digits(text) {
            "It holds a comment that runs by a version of six digits, which this server reads as one of five.".to_string()
        } else {
            return Ok(());
        };
        Err(Error::new(format!("{}\n{why}\n{AGAIN}", crate::sql::shown(text))))
    }

    fn on(&self, mode: &str) -> bool {
        self.mode.split(',').any(|m| m.eq_ignore_ascii_case(mode))
    }

    fn options(&self) -> Options {
        // A version a server writes otherwise (`8.0.mysql_aurora.3.04.0`) is read high where a part
        // isn't a number: a comment it may skip is read as code, never one it runs as a comment.
        let mut parts = self.version.split('.').map(|n| n.split(|c: char| !c.is_ascii_digit()).next().and_then(|d| d.parse::<u32>().ok()).unwrap_or(99).min(99));
        let mut part = || parts.next().unwrap_or(99);
        let version = part() * 10_000 + part() * 100 + part();
        Options { backslash_escapes: !self.on("NO_BACKSLASH_ESCAPES"), ansi_quotes: self.on("ANSI_QUOTES"), ignore_space: self.on("IGNORE_SPACE"), version, ..Default::default() }
    }

    /// The statement as [`crate::sql::split_statements`] reads what this session reads in it: a name
    /// in backticks, and a string empty.
    fn plain(&self, text: &str) -> String {
        let ansi = self.on("ANSI_QUOTES");
        plain(tokens(&syntax::mysql::parse_tree_with(text, self.options())).into_iter().map(|(start, end)| {
            let token = &text[start..end];
            let token = match (token.chars().next(), token.get(1..token.len().saturating_sub(1))) {
                (Some('"'), Some(name)) if ansi => format!("`{}`", name.replace("\"\"", "\"").replace('`', "``")),
                (Some('"' | '\''), _) => "''".to_string(),
                _ => token.to_string(),
            };
            (start, end, token)
        }))
    }
}

/// Whether a text holds `/*!` and six digits before whitespace, which MySQL 8.4 reads as a version of
/// six digits and an older server as one of five, the sixth the comment's first character.
fn six_digits(text: &str) -> bool {
    text.match_indices("/*!").any(|(at, _)| {
        let rest = &text.as_bytes()[at + 3..];
        rest.len() > 6 && rest[..6].iter().all(u8::is_ascii_digit) && rest[6].is_ascii_whitespace()
    })
}

/// Where each token of a text starts and ends.
fn tokens(tree: &syntax::Tree<'_>) -> Vec<(usize, usize)> {
    tree.leaves_of(tree.root).map(|l| tree.node(l)).filter(|l| l.end > l.start).map(|l| (l.start as usize, l.end as usize)).collect()
}

/// A statement's tokens on one line, a space where anything was between two.
fn plain(tokens: impl Iterator<Item = (usize, usize, String)>) -> String {
    let (mut out, mut last) = (String::new(), None);
    for (start, end, token) in tokens {
        if last.is_some_and(|last| last < start) {
            out.push(' ');
        }
        out.push_str(&token);
        last = Some(end);
    }
    out
}

/// Refuses a statement that reaches past a shadow, as the check of a file does.
fn refuse(statement: &str, d: Dialect) -> Result<(), Error> {
    let Some(found) = crate::sql::unreplayable(statement, d) else { return Ok(()) };
    let mut why = found.why;
    if let Some(first) = why.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    let instead = found.instead.map(|instead| format!("\n{instead}")).unwrap_or_default();
    Err(Error::new(format!("{}\n{why}.{instead}\n{AGAIN}", found.statement)))
}

/// Refuses a Postgres or SQLite text, which a shadow is about to be sent whole, where a statement of it
/// as the grammar reads it reaches past the shadow.
pub(crate) fn written(text: &str, d: Dialect) -> Result<(), Error> {
    let grammar = match d {
        Dialect::Postgres => syntax::Dialect::Postgres,
        Dialect::Sqlite => syntax::Dialect::Sqlite,
        Dialect::Mysql => return Ok(()),
    };
    let tree = syntax::parse(grammar, text);
    let tokens = tokens(&tree);
    let mut statements = syntax::statements(grammar, &tree);
    if d == Dialect::Postgres {
        // `create schema` holds statements of its own.
        statements.extend(tree.nodes.iter().filter(|n| !n.leaf && n.kind != syntax::ERROR_KIND && syntax::postgres::kind_name(n.kind) == "schema_stmt").map(|n| (n.start, n.end)));
    }
    for (start, end) in statements {
        let from = tokens.partition_point(|(at, _)| *at < start as usize);
        let own = tokens[from..].iter().take_while(|(_, at)| *at <= end as usize);
        let own = plain(own.map(|(start, end)| (*start, *end, text[*start..*end].to_string())));
        refuse(&own, d)?;
        if let Some(why) = crate::past::reaches(&own, d) {
            return Err(Error::new(format!("{}\n{why}\n{AGAIN}", crate::sql::shown_in(&own, d))));
        }
    }
    // Where the grammar can't read it, what begins after any `;` may begin a statement.
    if !tree.errors.is_empty() {
        for part in text.split(';') {
            refuse(part, d)?;
            if let Some(why) = crate::past::reaches(part.trim(), d) {
                return Err(Error::new(format!("{}\n{why}\n{AGAIN}", crate::sql::shown_in(part.trim(), d))));
            }
        }
    }
    Ok(())
}

/// Whether a Postgres text, which a query of ours reads as a sequence, is one of the two Reylo's own
/// plans write: the sequence's name as a string, or `pg_get_serial_sequence` of two strings. Any other
/// expression could run a function, so it is never evaluated.
pub(crate) fn one_expression(text: &str) -> bool {
    use crate::sql::TokenKind::{Str, Symbol, Word};
    let t = crate::sql::tokenize(text, Dialect::Postgres);
    let is = |k: usize, kind: crate::sql::TokenKind, s: &str| t.get(k).is_some_and(|x| x.kind == kind && (s.is_empty() || x.text.eq_ignore_ascii_case(s)));
    let plain = |k: usize| is(k, Str, "") && t[k].text.starts_with('\'');
    match t.len() {
        1 => plain(0),
        6 => is(0, Word, "pg_get_serial_sequence") && is(1, Symbol, "(") && plain(2) && is(3, Symbol, ",") && plain(4) && is(5, Symbol, ")"),
        _ => false,
    }
}

/// Refuses a Postgres shadow whose session reads a text otherwise than the grammar does, as one an
/// earlier migration set (`standard_conforming_strings`, `client_encoding`) reads it. A deploy runs every
/// migration on one session, so the shadow keeps what they set rather than set it back: what the next
/// one makes would differ from what the deploy makes.
pub(crate) async fn readable(db: &mut Db) -> Result<(), Error> {
    if db.dialect() != Dialect::Postgres {
        return Ok(());
    }
    let rows = db.rows("select pg_catalog.current_setting('standard_conforming_strings') as strings, pg_catalog.current_setting('client_encoding') as encoding").await?;
    let (strings, encoding) = rows.first().map(|r| (r.text("strings").to_string(), r.text("encoding").to_string())).unwrap_or_default();
    if strings == "on" && encoding.eq_ignore_ascii_case("UTF8") {
        return Ok(());
    }
    Err(Error::new(format!("The shadow's session reads text with standard_conforming_strings {strings} and client_encoding {encoding}, as a migration before set it, so what the next one does can't be told.\n{AGAIN}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(sql: &str, dialect: Dialect) -> Option<String> {
        written(sql, dialect).err().map(|e| e.message)
    }

    #[test]
    fn no_statement_hides_in_anothers_text() {
        for sql in ["create domain atomic as int; create table function (begin atomic); create role hidden login", "-- c\rcreate role hidden", "create\x0brole hidden", "create schema s create table t (id int) grant connect on database other to public", "create user mapping superuser", "drop user if exists mapping, victim", "select E'\\xe9'; create domain atomic as int; create table function (begin atomic); create role hidden", "create function f() returns int language sql begin atomic select case when true then 1 end; end; alter system set work_mem = 1"] {
            assert!(refused(sql, Dialect::Postgres).is_some(), "{sql:?}");
        }
        for sql in ["create table trigger (begin int); attach 'x.db' as x", "create table t (a int); create trigger begin after insert on t begin select 1; end; attach 'x.db' as x", "\u{feff}attach 'x.db' as x", "select $a::b('x;y) ; attach 'x.db' as x", "vacuum into 'x.db'"] {
            assert!(refused(sql, Dialect::Sqlite).is_some(), "{sql:?}");
        }
        for (sql, dialect) in [("create function f() returns int language sql begin atomic select case when true then 1 end; end; create table t (id int)", Dialect::Postgres), ("do $$ begin execute 'create role r'; end $$", Dialect::Postgres), ("create user mapping if not exists for current_user server s", Dialect::Postgres), ("drop user mapping if exists for public server s", Dialect::Postgres), ("create schema s create table t (id int) grant select on t to public", Dialect::Postgres), ("create table t (a int); create trigger r after insert on t begin select case when 1 then 2 end; end; vacuum", Dialect::Sqlite)] {
            assert_eq!(refused(sql, dialect), None, "{sql:?}");
        }
    }

    #[test]
    fn a_value_read_from_a_file_is_one_expression() {
        assert!(one_expression("'public.users_id_seq'"));
        assert!(one_expression("pg_get_serial_sequence('users', 'id')"));
        assert!(!one_expression("nextval('s')"));
        assert!(!one_expression("public.f('x')"));
        assert!(!one_expression("E'users_id_seq'"));
        assert!(!one_expression("'pg_class'); create role hidden nologin ; select ('pg_class'"));
        assert!(!one_expression("'pg_class')::regclass; drop table t; select (1"));
        assert!(refused("create table t (id int); vacuum into 'x.db'; select (", Dialect::Sqlite).is_some());
    }

    #[test]
    fn a_statement_is_read_as_the_session_reads_it() {
        let session = |mode: &str| Session { mode: mode.into(), charset: "utf8mb4".into(), version: "8.4.11".into() };
        for (mode, sql) in [("ANSI_QUOTES", "insert into \"app\".\"b\" values (1)"), ("", "insert into --\x7f\n app.b values (1)"), ("", "/*!80000 truncate */ app . b"), ("NO_BACKSLASH_ESCAPES", "update a set n = '\\' where 1 in (select 1 from app.b)")] {
            assert!(refuse(&session(mode).plain(sql), Dialect::Mysql).is_err(), "{sql:?}");
        }
        for (mode, sql) in [("", "insert into a values (\"app\".\"b\")"), ("", "/*!99999 truncate app.b */ select 1"), ("", "insert into a values ('drop database app; ')"), ("ANSI_QUOTES", "insert into \"a.b\" values ('it''s')")] {
            assert!(refuse(&session(mode).plain(sql), Dialect::Mysql).is_ok(), "{sql:?}");
        }
        assert_eq!(session("").options().version, 80411);
        assert_eq!(Session { version: "8.0.mysql_aurora.3.04.0".into(), ..session("") }.options().version, 80099);
        assert_eq!(Session { version: "8.0.38-log".into(), ..session("") }.options().version, 80038);
        assert!(session("").readable("/*!080400 drop table x */").is_ok());
        assert!(Session { version: "8.0.38".into(), ..session("") }.readable("/*!080400 drop table x */").is_err());
        assert!(Session { version: "8.0.38".into(), ..session("") }.readable("/*!80038 drop table x */").is_ok());
        assert!(Session { charset: "gbk".into(), ..session("") }.readable("select 1").is_err());
        assert_eq!(session("").plain("drop  table\t`a b`, x /* c */ .y -- z"), "drop table `a b`, x .y");
    }

    #[test]
    fn a_statement_the_grammar_ends_needs_no_question() {
        fn split<'t>(sql: &'t str, mode: &str) -> Option<(&'t str, &'t str)> {
            by_grammar(sql, &Session { mode: mode.into(), charset: "utf8mb4".into(), version: "8.4.11".into() })
        }
        assert_eq!(split("insert into t values (null);\ninsert into audit values (row_count(), ';');", ""), Some(("insert into t values (null)", "insert into audit values (row_count(), ';');")));
        assert_eq!(split("insert into audit values (row_count(), ';');\n", ""), Some(("insert into audit values (row_count(), ';')", "")));
        assert_eq!(split("select ';'", ""), Some(("select ';'", "")));
        assert_eq!(split("create table event (begin int, n int); drop database main", ""), Some(("create table event (begin int, n int)", "drop database main")));
        // A body only the server ends, a statement the grammar can't read, or a comment before it.
        for sql in ["create procedure p(x int) begin case x when 1 then select 1; else select 2; end case; end; drop database main", "insert into a values ('x'; drop table b", "-- c\ndrop table b; select 1"] {
            assert_eq!(split(sql, ""), None, "{sql:?}");
        }
        // Where a backslash ends no string, the session reads the `;` outside one.
        assert_eq!(split("insert into a values ('\\'); drop table b", "NO_BACKSLASH_ESCAPES"), Some(("insert into a values ('\\')", "drop table b")));
    }

    #[test]
    fn a_prepared_statement_is_known_by_its_name() {
        assert_eq!(statement_name("prepare Upd from 'update t set n = 1'"), "upd");
        assert_eq!(statement_name("execute `upd`"), "upd");
        assert_eq!(statement_name("execute upd using @a"), "upd");
        assert_eq!(statement_name("prepare \"Q\" from 'set names gbk'"), "q");
    }

    #[test]
    fn every_probe_has_a_name_of_its_own() {
        let (a, b) = (probe_name(), probe_name());
        assert_ne!(a, b);
        assert!(a.starts_with("reylo_probe_") && a.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'), "{a}");
    }
}
