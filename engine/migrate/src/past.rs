//! What a MySQL migration would change outside the shadow it runs in. A shadow is a scratch database on
//! the target's own server, where a name that says its database reaches that database itself, the
//! target's own among them: `drop table if exists a, app.b` in a shadow drops the table of `app`. The
//! parser reads what a statement changes by such a name, under the shadow's version and `sql_mode`, and
//! the server says whether it is there to change, so what would change nothing runs. A read of another
//! database, the body of a routine, a trigger or an event, and a statement the parser can't read are
//! left to run.

use crate::db::{open_mysql, Db, Server};
use crate::held::AGAIN;
use crate::{Dialect, Error};
use std::collections::BTreeMap;
use std::sync::Mutex;
use syntax::{NodeId, Tree};

/// What to do about a statement a shadow on the target's server can't run.
const AWAY: &str = "To run it in shadows all the same, set shadow_url in .reylo.yaml to a MySQL server apart from this one, whose own databases it would change.";

/// The target's URL, by the name of each shadow that is on the server `shadow_url` names.
static APART: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

/// The shadow `name` is made for the target at `url`. Where no `shadow_url` names its server, the two are
/// one server: asked which they are, a proxy or a cluster may answer for either of its own.
pub(crate) fn made(name: &str, server: &Server, target: &str) {
    if matches!(server, Server::Mysql { url, .. } if url != target) {
        APART.lock().expect("the shadows").insert(name.to_string(), target.to_string());
    }
}

/// Why the shadow `name` can't run the statement, where it can't: what it changes is there to change, and
/// not on a server known to be apart from the target's. `named` says the server reads its names as they
/// are written.
pub(crate) async fn refusal(db: &mut Db, name: &str, statement: &str, tree: &Tree<'_>, named: bool) -> Option<String> {
    for change in changes(tree) {
        if named && !there(db, &change).await {
            continue;
        }
        let what = match change {
            Change::Table { database, table, .. } | Change::Made { database, table } => format!("change {database}.{table}"),
            Change::Locked { database, table } => format!("rebuild {database}.{table}"),
            Change::Replication => "change how this server replicates".to_string(),
            _ => "change this server itself".to_string(),
        };
        return reached(db, name, statement, &what).await;
    }
    None
}

/// Why the shadow `name` can't run a statement the parser can't read, where it can't: one that isn't a
/// read and names a database the server has, other than the shadow's own, by its name, or one that acts
/// on the server. Its words are `plain`, as the session reads them.
pub(crate) async fn unread(db: &mut Db, name: &str, statement: &str, plain: &str) -> Option<String> {
    let (server, databases) = unread_reach(plain);
    if server {
        return reached(db, name, statement, "change this server itself").await;
    }
    for database in databases.into_iter().filter(|database| !same(database, name)) {
        if asked(db, &format!("select 1 from information_schema.schemata where schema_name = {}", literal(&database))).await != Some(false) {
            return reached(db, name, statement, &format!("change the database {database}")).await;
        }
    }
    None
}

/// Whether the words of a statement the parser can't read say it acts on the server, and the
/// databases it names, where it isn't a read.
fn unread_reach(plain: &str) -> (bool, Vec<String>) {
    use crate::sql::TokenKind;
    let tokens = crate::sql::tokenize(plain, Dialect::Mysql);
    let words: Vec<String> = tokens.iter().map(|t| t.upper()).collect();
    let head = words.iter().take(4).cloned().collect::<Vec<_>>().join(" ");
    let has = |word: &str| words.iter().any(|w| w == word);
    let server_wide = ["CLONE", "RESET", "STOP", "START REPLICA", "START SLAVE", "START GROUP_REPLICATION", "CHANGE", "ALTER INSTANCE", "XA COMMIT", "XA ROLLBACK", "CREATE SPATIAL", "CREATE OR REPLACE SPATIAL", "DROP SPATIAL", "INSTALL", "UNINSTALL", "DROP FUNCTION"].iter().any(|h| head == *h || head.starts_with(&format!("{h} ")));
    let file = words.windows(2).any(|w| w[0] == "INTO" && matches!(w[1].as_str(), "OUTFILE" | "DUMPFILE"));
    let administers = tokens.windows(2).any(|w| w[1].text == "(" && administers(&w[0].text));
    if server_wide || file || administers || has("SONAME") || (head.starts_with("SET RESOURCE GROUP") && has("FOR")) {
        return (true, vec![]);
    }
    if words.first().is_some_and(|w| ["SELECT", "TABLE", "VALUES", "SHOW", "EXPLAIN", "DESCRIBE", "DESC", "HELP"].contains(&w.as_str())) {
        return (false, vec![]);
    }
    let name = |t: &crate::sql::Token| matches!(t.kind, TokenKind::Word | TokenKind::Quoted);
    let bare = |t: &crate::sql::Token| match t.kind {
        TokenKind::Quoted => t.text[1..t.text.len() - 1].replace("``", "`"),
        _ => t.text.clone(),
    };
    let mut databases: Vec<String> = tokens.windows(3).filter(|w| name(&w[0]) && w[1].text == "." && name(&w[2])).map(|w| bare(&w[0])).collect();
    // A database's name that starts with digits, which the words read as a number: `1app.b`.
    databases.extend(tokens.iter().filter(|t| t.kind == TokenKind::Number).filter_map(|t| t.text.split_once('.')).filter(|(database, _)| database.chars().any(|c| !c.is_ascii_digit())).map(|(database, _)| database.to_string()));
    (false, databases)
}

/// Whether a function of the server's own changes how it runs: its replication, group, keyring,
/// firewall, audit log, rewrite rules or version tokens.
fn administers(function: &str) -> bool {
    let name = function.rsplit('.').next().unwrap_or(function).trim_matches('`').to_ascii_lowercase();
    ["asynchronous_connection_failover_", "group_replication_", "keyring_", "version_tokens_", "audit_log_", "firewall_", "set_firewall_", "mysql_firewall_", "masking_dictionary_", "gen_dictionary_", "load_rewrite_rules", "flush_rewrite_rules", "service_get_", "service_release_"].iter().any(|prefix| name.starts_with(prefix))
}

/// Why the shadow `name` can't run the statement, which would do `what`, where it can't.
async fn reached(db: &mut Db, name: &str, statement: &str, what: &str) -> Option<String> {
    let target = APART.lock().expect("the shadows").get(name).cloned();
    let server = match &target {
        None => "a shadow on this server reaches as the migration does",
        Some(url) if apart(url, db).await.is_ok_and(|apart| apart) => return None,
        Some(_) => "a shadow on the server shadow_url names reaches as the migration does, and nothing this database's account may read tells that server apart from this database's: their server_uuid, what they replicate (performance_schema.replication_connection_configuration), their group or their GTIDs",
    };
    Some(format!("{}\nIt would {what}, which {server}.\n{AWAY}\n{AGAIN}", crate::sql::shown(statement)))
}

/// Whether the server has what `change` would change, which is nothing where it doesn't.
async fn there(db: &mut Db, change: &Change) -> bool {
    let persisted = "select 1 from performance_schema.persisted_variables";
    let ask = match change {
        Change::Table { database, table, column: None } | Change::Locked { database, table } => format!("select 1 from information_schema.tables where table_schema = {} and table_name = {}", literal(database), literal(table)),
        Change::Table { database, table, column: Some(column) } => format!("select 1 from information_schema.columns where table_schema = {} and table_name = {} and column_name = {}", literal(database), literal(table), literal(column)),
        Change::Made { database, table } => format!("select 1 from information_schema.schemata where schema_name = {d} and not exists (select 1 from information_schema.tables where table_schema = {d} and table_name = {})", literal(table), d = literal(database)),
        Change::Persisted(None) => persisted.to_string(),
        Change::Persisted(Some(name)) => format!("{persisted} where variable_name = {}", literal(name)),
        Change::Loadable { name, made } => format!("select 1 from (select count(*) as n from mysql.func where lower(name) = lower({})) f where (n = 0) = {made}", literal(name)),
        Change::Replication => "select 1 from performance_schema.replication_connection_configuration".to_string(),
        Change::Server => return true,
    };
    match asked(db, &ask).await {
        Some(there) => there,
        // A role that may not read the table that holds them may drop one where it may write it.
        None if matches!(change, Change::Loadable { made: false, .. }) => asked(db, "select 1 from information_schema.tables where table_schema = 'mysql' and table_name = 'func'").await != Some(false),
        None => true,
    }
}

/// Whether a query gives a row, or None where it isn't said: in a row of its own, which a session that
/// takes none (`sql_select_limit`) is given by the limit it names.
async fn asked(db: &mut Db, query: &str) -> Option<bool> {
    let rows = db.rows(&format!("select exists({query}) as y limit 1")).await.ok()?;
    // By its place: a session may give its names, as what they are called by, in bytes that are no text.
    match rows.first().and_then(|row| row.first()) {
        Some("1") => Some(true),
        Some("0") => Some(false),
        _ => None,
    }
}

/// Whether the target at `url` is on a server known not to take what the shadow's runs: not that server
/// by its name, nor one that shares its databases, and with no channel it replicates by, since nothing
/// tells where what arrives by one began: a replica's source may be a replica of the shadow's server,
/// and the transactions it has run hold none of that server's until one arrives.
async fn apart(url: &str, shadow: &mut Db) -> Result<bool, Error> {
    let target = &mut Db::Mysql(open_mysql(url).await?);
    let mut names = names(shadow).await?;
    let mut told = self::names(target).await?;
    if names.is_empty() || told.is_empty() {
        return Ok(false);
    }
    let schema = values(shadow, "select schema() as v limit 1").await?;
    if schema.len() != 1 || !schema[0].starts_with(crate::db::SHADOW_PREFIX) {
        return Ok(false);
    }
    names.extend(schema);
    let sees = format!("select schema_name as v from information_schema.schemata where schema_name = {}", literal(names.last().map_or("", |s| s)));
    // What can't be read tells nothing apart.
    for sql in ["select @@global.gtid_executed as v", "select member_id as v from performance_schema.replication_group_members", &sees] {
        told.extend(values(target, sql).await?);
    }
    let tied = names.iter().any(|name| told.iter().any(|t| t.to_ascii_lowercase().contains(&name.to_ascii_lowercase())));
    let channels = "select count(*) as v from performance_schema.replication_connection_configuration where channel_name not in ('group_replication_applier', 'group_replication_recovery')";
    let alone = values(target, channels).await.is_ok_and(|count| count == ["0"]);
    Ok(!tied && alone)
}

/// What a server is known by, to the others it shares its databases with or that replicate them.
async fn names(db: &mut Db) -> Result<Vec<String>, Error> {
    let mut names: Vec<String> = Vec::new();
    for sql in ["show global variables where variable_name in ('server_uuid', 'group_replication_group_name')", "show global status where variable_name = 'wsrep_cluster_state_uuid'"] {
        names.extend(db.rows(sql).await?.iter().map(|row| row.text("Value").to_string()));
    }
    Ok(names.into_iter().filter(|name| !name.is_empty()).collect())
}

async fn values(db: &mut Db, sql: &str) -> Result<Vec<String>, Error> {
    Ok(db.rows(sql).await?.iter().filter_map(|row| row.first()).map(String::from).filter(|v| !v.is_empty()).collect())
}

/// A text as a literal no `sql_mode` reads otherwise.
fn literal(text: &str) -> String {
    format!("_utf8mb4 x'{}'", crate::cache::hex(text.as_bytes()))
}

/// What a statement changes outside its database.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Change {
    /// A table, or a view, of a database the statement names, with the column it sets where the
    /// statement doesn't say whose that is.
    Table { database: String, table: String, column: Option<String> },
    /// A table it puts in a database it names.
    Made { database: String, table: String },
    /// A setting the server persists, or all of them.
    Persisted(Option<String>),
    /// A loadable function, made or dropped. MySQL drops one before a stored function of the name.
    Loadable { name: String, made: bool },
    /// The server's logs, an undo tablespace, its instance, a file it writes, another session's
    /// transaction.
    Server,
    /// Where the server replicates from, where it does.
    Replication,
    /// A table of a database the statement names, rebuilt, its rows kept.
    Locked { database: String, table: String },
}

/// Why a Postgres or SQLite statement reaches past a shadow, where [`crate::sql::unreplayable`] doesn't
/// say so.
pub(crate) fn reaches(statement: &str, d: Dialect) -> Option<&'static str> {
    let words: Vec<String> = crate::sql::tokenize(statement, d).iter().map(|t| t.upper()).collect();
    let word = |k: usize| words.get(k).map_or("", String::as_str);
    match d {
        Dialect::Sqlite if word(0) == "VACUUM" && words.iter().any(|w| w == "INTO") => Some("It writes a database file, in a shadow as in the migration."),
        // A user mapping is named by who it is `for`, and a role may be called `mapping`.
        Dialect::Postgres if matches!(word(0), "CREATE" | "ALTER" | "DROP") && word(1) == "USER" && word(2) == "MAPPING" && !matches!(word(3), "FOR" | "IF") => Some("It changes a role, which belongs to the server."),
        _ => None,
    }
}

/// Whether the statement changes something outside its database, there or not.
pub(crate) fn changes_outside(tree: &Tree<'_>) -> bool {
    !changes(tree).is_empty()
}

/// What the text's statements change outside its database.
fn changes(tree: &Tree<'_>) -> Vec<Change> {
    // What the parser repairs is a guess at what was meant, and is none it read.
    let statements = if tree.errors.is_empty() { find(tree, tree.root, &["Statement"], &["Statement"]) } else { vec![] };
    statements.into_iter().filter_map(|id| tree.children(id).first()).flat_map(|own| changed(tree, *own)).collect()
}

fn changed(tree: &Tree<'_>, own: NodeId) -> Vec<Change> {
    let kind = |id: NodeId| syntax::mysql::kind_name(tree.node(id).kind);
    let has = |id: NodeId, words: &[&str]| tree.children(id).iter().any(|c| words.contains(&kind(*c)));
    let named = |id: NodeId| match parts(tree, id).as_slice() {
        [database, table] => Some((database.clone(), table.clone())),
        _ => None,
    };
    let tables = |id: NodeId| find(tree, id, &["TableName"], &[]);
    let table = |id: NodeId| named(id).map(|(database, table)| Change::Table { database, table, column: None });
    let made = |id: NodeId| named(id).map(|(database, table)| Change::Made { database, table });
    // A file it writes on the server, or a function of the server's own that changes how it runs.
    let leaves: Vec<&str> = tree.leaves_of(own).map(kind).collect();
    let calls = find(tree, own, &["FunctionCallGeneric"], &[]).into_iter().filter_map(|call| tree.slice(call).split('(').next().map(str::trim).map(String::from));
    if leaves.windows(2).any(|w| w[0] == "\"INTO\"" && matches!(w[1], "\"OUTFILE\"" | "\"DUMPFILE\"")) || calls.into_iter().any(|name| administers(&name)) {
        return vec![Change::Server];
    }
    let rebuilt = |id: NodeId| named(id).map(|(database, table)| Change::Locked { database, table });
    match kind(own) {
        "OptimizeTableStmt" => tables(own).into_iter().filter_map(rebuilt).collect(),
        // It drops the session's own tables alone.
        "DropTableStmt" if find(tree, own, &["OptTemporary"], &[]).into_iter().any(|id| has(id, &["\"TEMPORARY\""])) => vec![],
        "DropTableStmt" | "DropViewStmt" | "DropIndexStmt" => tables(own).into_iter().filter_map(table).collect(),
        "RenameTableStmt" => find(tree, own, &["TableToTable"], &[])
            .into_iter()
            .flat_map(|pair| tables(pair).into_iter().enumerate().filter_map(|(k, id)| if k == 0 { table(id) } else { made(id) }).collect::<Vec<_>>())
            .collect(),
        "AlterTableStmt" => find(tree, own, &["AlterTableSpec"], &[]).into_iter().filter(|id| has(*id, &["\"RENAME\""])).flat_map(tables).filter_map(made).collect(),
        "UpdateStmt" => find(tree, own, &["UpdateStmtNoWith"], &["SubSelect"]).into_iter().flat_map(|id| updated(tree, id)).collect(),
        "DeleteFromStmt" => find(tree, own, &["DeleteWithoutUsingStmt", "DeleteWithUsingStmt"], &["SubSelect"]).into_iter().flat_map(|id| deleted(tree, id)).collect(),
        // A repair from the definition alone may lose rows; another, as `analyze` and `optimize` do, keeps them.
        "TableRepairStmt" if tree.leaves_of(own).any(|id| kind(id) == "\"USE_FRM\"") => tables(own).into_iter().filter_map(table).collect(),
        "BinlogStmt" | "AlterInstanceStmt" => vec![Change::Server],
        "XaStmt" if has(own, &["\"COMMIT\"", "\"ROLLBACK\""]) => vec![Change::Server],
        "AnalyzeTableStmt" if has(own, &["\"HISTOGRAM\""]) => tables(own).into_iter().filter_map(table).collect(),
        "ResetLogsStmt" if has(own, &["\"REPLICA\""]) => vec![Change::Replication],
        "ResetPersistStmt" => vec![Change::Persisted(parts(tree, own).pop())],
        "ResetLogsStmt" if has(own, &["\"BINARY\"", "\"MASTER\""]) => vec![Change::Server],
        "CreateTablespaceStmt" | "AlterTablespaceStmt" | "DropTablespaceStmt" => vec![Change::Server],
        "CreateFunctionStmt" if has(own, &["\"SONAME\""]) => tree.children(own).iter().find(|c| kind(**c) == "Identifier").and_then(|id| parts(tree, *id).pop()).map(|name| Change::Loadable { name, made: true }).into_iter().collect(),
        "DropFunctionStmt" => match find(tree, own, &["TableName"], &[]).first().map_or_else(|| parts(tree, own), |id| parts(tree, *id)).as_slice() {
            [name] => vec![Change::Loadable { name: name.clone(), made: false }],
            _ => vec![],
        },
        _ => vec![],
    }
}

/// A table an `update` or a `delete` lists, by its name and the alias it gives it.
struct Listed {
    database: Option<String>,
    table: String,
    alias: Option<String>,
}

impl Listed {
    /// Whether the statement calls it `name`.
    fn called(&self, name: &str) -> bool {
        same(self.alias.as_ref().unwrap_or(&self.table), name)
    }

    /// The change of it, where it is another database's: of `column`, where the server is to say whose
    /// that is.
    fn change(&self, column: Option<&String>) -> Option<Change> {
        Some(Change::Table { database: self.database.clone()?, table: self.table.clone(), column: column.cloned() })
    }
}

/// Whether two names are one to a server that folds their case, which one that doesn't takes for two.
fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The tables an `update` or a `delete` lists. A subquery's are read.
fn listed(tree: &Tree<'_>, id: NodeId) -> Vec<Listed> {
    let kind = |id: NodeId| syntax::mysql::kind_name(tree.node(id).kind);
    let lists = tree.children(id).iter().filter(|c| matches!(kind(**c), "TableRef" | "TableRefs"));
    lists
        .flat_map(|list| find(tree, *list, &["TableFactor"], &["SubSelect"]))
        .filter_map(|factor| {
            let mut name = parts(tree, *tree.children(factor).iter().find(|c| kind(**c) == "TableName")?);
            let (table, database) = (name.pop()?, name.pop());
            let alias = find(tree, factor, &["TableAsName"], &["SubSelect"]).first().and_then(|a| parts(tree, *a).pop());
            Some(Listed { database, table, alias })
        })
        .collect()
}

/// What an `update` sets: a column by its table's name or its alias, with its database or without.
fn updated(tree: &Tree<'_>, update: NodeId) -> Vec<Change> {
    let listed = listed(tree, update);
    let columns = find(tree, update, &["Assignment"], &["SubSelect"]).into_iter().filter_map(|a| tree.children(a).first().map(|c| parts(tree, *c)));
    let of = |mut column: Vec<String>| {
        let (name, table, database) = (column.pop(), column.pop(), column.pop());
        let meant: Vec<&Listed> = listed.iter().filter(|l| table.as_ref().is_none_or(|t| l.called(t)) && database.as_ref().is_none_or(|d| l.database.as_ref().is_some_and(|own| same(own, d)))).collect();
        // A name that calls none of them is left to the server: any of them may have the column, but for
        // one it may hold back from what it lists (a key it made itself).
        let name = name.filter(|name| !same(name, "my_row_id"));
        let (meant, whose) = if meant.is_empty() { (listed.iter().collect(), name) } else { (meant, name.filter(|_| table.is_none())) };
        meant.into_iter().filter_map(|l| l.change(whose.as_ref())).collect::<Vec<_>>()
    };
    columns.flat_map(of).collect()
}

/// What a `delete` deletes from: a table by its name, or by its alias, which no database goes with. A
/// name with no database that is no alias is the shadow's own table, whatever others share it.
fn deleted(tree: &Tree<'_>, delete: NodeId) -> Vec<Change> {
    let listed = listed(tree, delete);
    let of = |target: NodeId| match parts(tree, target).as_slice() {
        [database, table] => vec![Change::Table { database: database.clone(), table: table.clone(), column: None }],
        [table] => {
            let aliased = |l: &&Listed| l.called(table) && (l.alias.is_some() || l.database.is_none());
            // A name that calls none of them is left to the server, which may fold it otherwise.
            let all = !listed.iter().any(|l| aliased(&l));
            listed.iter().filter(|l| all || aliased(l)).filter_map(|l| l.change(None)).collect()
        }
        _ => vec![],
    };
    find(tree, delete, &["TableNameOptWild"], &["SubSelect"]).into_iter().flat_map(of).collect()
}

/// The parts of a dotted name, without their quotes.
fn parts(tree: &Tree<'_>, name: NodeId) -> Vec<String> {
    let bare = |text: &str| ['`', '"'].into_iter().find_map(|q| Some(text.strip_prefix(q)?.strip_suffix(q)?.replace(&format!("{q}{q}"), &q.to_string()))).unwrap_or_else(|| text.to_string());
    find(tree, name, &["Identifier"], &[]).into_iter().map(|id| bare(tree.slice(id))).collect()
}

/// The nodes of `kinds` at or under `id`, in their order, but for what is under a node of `but`.
fn find(tree: &Tree<'_>, id: NodeId, kinds: &[&str], but: &[&str]) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack = vec![id];
    while let Some(id) = stack.pop() {
        let n = tree.node(id);
        if n.leaf {
            continue;
        }
        let kind = if n.kind == syntax::ERROR_KIND { "" } else { syntax::mysql::kind_name(n.kind) };
        if kinds.contains(&kind) {
            out.push(id);
        }
        if !but.contains(&kind) {
            stack.extend(tree.children(id).iter().rev());
        }
    }
    out
}

#[cfg(test)]
fn all(sql: &str) -> Vec<String> {
    let said = |change| match change {
        Change::Table { database, table, column } => format!("{database}.{table}{}", column.map(|c| format!(" if it has {c}")).unwrap_or_default()),
        Change::Made { database, table } => format!("{database}.{table}, made"),
        Change::Persisted(name) => format!("{}, persisted", name.unwrap_or("every setting".to_string())),
        Change::Loadable { name, made } => format!("the loadable function {name}, {}", if made { "made" } else { "dropped" }),
        Change::Server => "the server".to_string(),
        Change::Replication => "the replication".to_string(),
        Change::Locked { database, table } => format!("{database}.{table}, rebuilt"),
    };
    changes(&syntax::mysql::parse_tree(sql)).into_iter().map(said).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_by_another_databases_name_is_found_wherever_the_statement_names_it() {
        for (sql, found) in [
            ("drop table a, app.b", "app.b"),
            ("drop tables app.b", "app.b"),
            ("drop table if exists a, `app`.`b`", "app.b"),
            ("drop view v, app.vv", "app.vv"),
            ("drop index i on app.b", "app.b"),
            ("rename tables app.b to c", "app.b"),
            ("rename table a to c, app.b to d", "app.b"),
            ("rename tables a to app.c", "app.c, made"),
            ("alter table a rename as app.c", "app.c, made"),
            ("alter table a rename app.c", "app.c, made"),
            ("alter table a rename = app.c", "app.c, made"),
            ("alter table a add column z int, rename app.c", "app.c, made"),
            ("update ignore app.b set n = 1", "app.b if it has n"),
            ("update low_priority app.b set b.n = 1", "app.b"),
            ("update (app.b) set n = 1", "app.b if it has n"),
            ("update a, app.b set app.b.n = 1", "app.b"),
            ("update a, app.b as z set z.n = 1", "app.b"),
            ("update a, app.b as z set app.z.n = 1", "app.b"),
            ("update b as z, app.b set b.n = 1", "app.b"),
            ("update a, app.b as É set é.n = 1", "app.b"),
            ("update a, app.b set c.n = 1", "app.b if it has n"),
            ("update a straight_join app.b set app.b.n = 1", "app.b"),
            ("with w as (select 1) update w, app.b set app.b.n = 1", "app.b"),
            ("delete app.b from a, app.b", "app.b"),
            ("delete z from a, app.b as z", "app.b"),
            ("delete from a, app.b using a, app.b", "app.b"),
            ("/*!80000 drop table a, app.b */", "app.b"),
            ("drop table a, app.b;", "app.b"),
            ("delete İ from a, app.b as i", "app.b"),
            ("repair tables a, app.my use_frm", "app.my"),
            ("update a, app.g set my_row_id = 1", "app.g"),
            ("binlog 'x'", "the server"),
            ("xa commit 'x'", "the server"),
            ("optimize table a, app.b", "app.b, rebuilt"),
            ("select group_replication_set_as_primary('x')", "the server"),
            ("do asynchronous_connection_failover_add_source('c', 'h', 3306, '', 50)", "the server"),

            ("select 1 into outfile '/tmp/x'", "the server"),
            ("select 1 from a into dumpfile '/tmp/x'", "the server"),
            ("analyze table app.b update histogram on n", "app.b"),
            ("reset replica all", "the replication"),
            ("reset persist", "every setting, persisted"),
            ("reset persist if exists max_connections", "max_connections, persisted"),
            ("reset binary logs and gtids", "the server"),
            ("reset master", "the server"),
            ("create undo tablespace u add datafile 'u.ibu'", "the server"),
            ("create function f returns int soname 'f.so'", "the loadable function f, made"),
            ("create aggregate function if not exists f returns real soname 'f.so'", "the loadable function f, made"),
            ("drop function f", "the loadable function f, dropped"),
            ("drop function if exists `f`", "the loadable function f, dropped"),
        ] {
            assert_eq!(all(sql), [found], "{sql}");
        }
    }

    /// What a statement may put before and around the name of a table it changes, by MySQL's grammar
    /// (`sql_yacc.yy`: `table_reference` and what it holds): of the statements that reach another
    /// database by its name, the check of a file finds the others ([`crate::sql::unreplayable`]).
    #[test]
    fn a_change_is_found_in_every_place_the_grammar_has_for_it() {
        let places = ["T", "(T)", "((T))", "a, T", "T, a", "(a, T)", "a, (T, a2)", "a join T on a.id = T.id", "a join (T)", "a inner join T using (id)", "T cross join a", "a straight_join T", "a straight_join T on true", "a left join T on true", "T right outer join a using (id)", "a natural join T", "a natural left outer join (T)", "{oj a left outer join T on true}", "{oj (T)}", "a, {oj T natural join (a2)}", "T use index (i)", "T ignore key for join (i), a", "T force index for order by (i)", "T partition (p0)", "a, (select 1 as x) as d, T", "(select 1) as d (x) join T", "a, lateral (select 1) d (x), T", "a join (T, (select 1) as d (x)) on true", "json_table('[1]', '$[*]' columns (x int path '$')) as j, T"];
        let mut forms: Vec<String> = Vec::new();
        for with in ["", "with w as (select 1) ", "with recursive w as (select 1 as x) ", "with w (x) as (select 1), v as (select 2) "] {
            for (place, (table, alias, name)) in places.iter().flat_map(|p| [("app.b", "", "app.b"), ("app.b", " as z", "z"), ("`app`.`b`", " z", "z"), ("app . b", "", "app/**/.b")].map(|t| (p, t))) {
                // An alias goes after a table's partitions and before its index hints.
                let at = match place.replace("T.id", &format!("{name}.id")) {
                    at if at.contains("T partition (p0)") => at.replace("T partition (p0)", &format!("{table} partition (p0){alias}")),
                    at => at.replace('T', &format!("{table}{alias}")),
                };
                for modifiers in ["", "low_priority ", "ignore ", "low_priority ignore "] {
                    forms.extend([format!("{with}update {modifiers}{at} set {name}.n = 1"), format!("{with}update {modifiers}{at} set {name}.n = default"), format!("{with}update {modifiers}{at} set n = 1"), format!("{with}update {modifiers}{at} set a.n = 1, {name}.n := 2")]);
                    let alone = if alias.is_empty() { "b" } else { "app.z" };
                    forms.push(format!("{with}update {modifiers}{at} set {alone}.n = 1"));
                }
                for modifiers in ["", "low_priority ", "quick ", "ignore ", "low_priority quick ignore "] {
                    forms.extend([format!("{with}delete {modifiers}{name} from {at}"), format!("{with}delete {modifiers}{name}.* from {at}"), format!("{with}delete {modifiers}a, {name} from {at}"), format!("{with}delete {modifiers}from {name} using {at}"), format!("{with}delete {modifiers}from a, {name}.* using {at} where true")]);
                }
            }
        }
        for tables in ["app.b", "app.b, a", "a, app.b", "a, a2, app . b", "a, `app`.b"] {
            for (if_exists, end) in ["", "if exists "].into_iter().flat_map(|i| ["", " restrict", " cascade"].map(|end| (i, end))) {
                forms.extend(["table", "tables", "view"].map(|kind| format!("drop {kind} {if_exists}{tables}{end}")));
            }
        }
        forms.extend(["", " algorithm = copy", " algorithm inplace", " lock = none", " algorithm = copy lock shared", " lock = none algorithm = default"].map(|with| format!("drop index i on app.b{with}")));
        for tables in ["app.b to c", "a to app.c", "a to c, app.b to d", "a to c, a2 to app.d", "app.b to app.c"] {
            forms.extend(["table", "tables"].map(|kind| format!("rename {kind} {tables}")));
        }
        for rename in ["rename app.c", "rename to app.c", "rename as app.c", "rename = app.c", "rename app . c"] {
            forms.extend([format!("alter table a {rename}"), format!("alter table a add z int, {rename}"), format!("alter table a {rename}, lock = none"), format!("alter table a rename c, {rename}")]);
        }
        let missed: Vec<&String> = forms.iter().filter(|sql| crate::sql::unreplayable(sql, crate::Dialect::Mysql).is_none() && all(sql).is_empty()).collect();
        assert!(missed.is_empty(), "{} of {} forms, as {:?}", missed.len(), forms.len(), &missed[..missed.len().min(20)]);
    }

    #[test]
    fn a_read_of_another_database_a_body_and_a_name_of_its_own_are_none() {
        for sql in [
            "drop table a, b",
            "drop temporary table if exists a, app.b",
            "analyze table a, app.b",
            "lock tables a write",
            "lock tables a write, app.b read",
            "explain analyze update a, app.b set app.b.n = 1",
            "lock instance for backup",
            "create table m (id int) engine = merge union = (a, app.b)",
            "select group_concat(n) from a",
            "repair table a, app.b",
            "update a, app.b set a.n = app.b.n where a.id = app.b.id",
            "update a set n = (select max(n) from app.b)",
            "update a as app, app.b set app.n = 1",
            "update b, app.b as c set b.n = 1",
            "delete a from a, app.b where a.id = app.b.id",
            "delete b from b, app.b where b.id = app.b.id",
            "delete b from a as b, app.b",
            "insert into a select app.b.id, 1 from a, app.b",
            "create table r as select a.id from a, app.b",
            "select app.f()",
            "explain update a, app.b set app.b.n = 1",
            "insert into notes values ('it\\'s; drop table a, app.b; ')",
            "alter table a rename column app to b, rename index i to j",
            "/*!99999 drop table a, app.b */",
            "drop table a, app.b from",
            "create procedure p() begin drop table a, app.b; end",
            "create trigger t before insert on a for each row update a, app.b set app.b.n = 1",
            "create event e on schedule every 1 day do delete app.b from a, app.b",
            "create function f() returns int deterministic return 1",
            "drop procedure p",
            "xa start 'x'",
            "select dumpfile from a",
            "analyze table a, app.b",
        ] {
            assert_eq!(all(sql), Vec::<String>::new(), "{sql}");
        }
        assert_eq!(all("update a, app.b set m = app.b.id"), ["app.b if it has m"]);
    }

    #[test]
    fn a_statement_the_parser_cant_read_is_held_by_what_it_names() {
        for (sql, server, named) in [
            ("drop table if exists current_role , app.b", false, vec!["app"]),
            ("update low_priority app.b set n = (select 0 as current_role)", false, vec!["app"]),
            ("alter table a add z int visible , rename `app`.c", false, vec!["app"]),
            ("select app.b.n from app.b where n sounds like 1", false, vec![]),
            ("clone local data directory = ''", true, vec![]),
            ("reset persist validate_password.length", true, vec![]),
            ("create spatial reference system 1 name ''", true, vec![]),
            ("create or replace view v as select 1", false, vec![]),
            ("select 1 into outfile '/tmp/x' sounds like", true, vec![]),
            ("create function f returns int soname 'x.so' current_role", true, vec![]),
            ("drop table if exists current_role , 1app.b", false, vec!["1app"]),
            ("explain analyze delete current_role from a , app.b", false, vec![]),
            ("set resource group rg for 1 , 2", true, vec![]),
            ("select keyring_key_remove ( 'k' , 'u' ) , current_role", true, vec![]),
        ] {
            let (s, n) = unread_reach(sql);
            assert_eq!((s, n.iter().map(String::as_str).collect::<Vec<_>>()), (server, named), "{sql}");
        }
    }
}
