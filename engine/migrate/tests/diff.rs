//! The diff engine's cases, `tests/diff/<database>/<case>/`: `v1.sql` (with `seed.sql`'s rows) is
//! the database as it is, `v2.sql` the schema it should have. Each case builds both, plans from
//! one to the other, runs the plan on the first as a deploy runs its files, and requires its catalog to equal the second's
//! and every table both have to keep its own rows, value for value (a partitioned table's are its partitions'); `server.sql`, where a case has one, makes what it
//! needs of the server itself (a role), and `check.sql` runs after the plan, so a case can require
//! what no catalog shows (an identity that gives an unused value next); `renames.txt` states
//! renames as `reylo migrate new --rename` does, one `<old id> -> <new id>` to a line, which the way
//! back states the other way round. Planned again after it, the
//! database needs nothing more. Then the same database goes back to v1, with its rows, as a rewind
//! takes it, and up to v2 again, unless the case's `one-way.txt` says why it can't: each leg must
//! reach the other side's catalog, keep every row and the values of each column both sides have, and
//! leave nothing for a second plan. Where the way back can't hold those rows, `back-fails.txt` names
//! the error it must fail with, and the round trip runs without them. The plan is kept beside the case as `plan.sql`,
//! compared like the oracle's expected output: `REYLO_BLESS=1` writes it. Postgres's cases run
//! against the server `REYLO_TEST_PG` names, and are skipped where it is not set.

use reylo_migrate::catalog::{catalog, difference};
use reylo_migrate::db::{with_database, Db};
use reylo_migrate::{diff, locks, sql::runs_alone, Dialect};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::future::Future;
use std::sync::{Arc, LazyLock};
use tokio::sync::Semaphore;
use tokio::task::{JoinSet, LocalSet};

fn cases(dialect: &str) -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/diff").join(dialect);
    let mut out: Vec<PathBuf> = std::fs::read_dir(root).unwrap().map(|e| e.unwrap().path()).filter(|p| p.is_dir()).collect();
    out.sort();
    if let Ok(only) = std::env::var("REYLO_CASE") {
        out.retain(|p| p.file_name().is_some_and(|n| n.to_string_lossy().contains(&only)));
    }
    out
}

/// A table's rows, column by column, as text, sorted: `columns` are `(name before the plan, type
/// before it)`.
#[derive(PartialEq)]
struct Rows {
    table: String,
    columns: Vec<(String, String)>,
    rows: Vec<Vec<String>>,
}

/// Each table's rows. A generated column is left out, whose values follow its expression, and so is
/// each `table.column` in `skip`. After the plan (`before` given), `renamed` gives a table's and a
/// column's name before it for its name after, and each column the table had before and still has
/// is read as its type was, so that a type the plan changed is held to the values it had.
async fn values(db: &mut Db, before: Option<&[Rows]>, renamed: &std::collections::BTreeMap<String, String>, skip: &[String]) -> Vec<Rows> {
    let tables = db.rows("select format('%I.%I', schemaname, tablename) as t from pg_tables where schemaname not in ('pg_catalog', 'information_schema') order by 1").await.unwrap();
    let mut out = Vec::new();
    for t in tables {
        let table = t.text("t").to_string();
        let here: Vec<(String, String)> = db
            .rows(&format!("select format('%I', attname) as c, format_type(atttypid, atttypmod) as ty from pg_attribute where attrelid = '{table}'::regclass and attnum > 0 and not attisdropped and attgenerated = '' order by attnum"))
            .await
            .unwrap()
            .iter()
            .map(|r| (r.text("c").to_string(), r.text("ty").to_string()))
            .collect();
        // Each column as (its name and type before the plan, its name now).
        let columns: Vec<((String, String), String)> = match before {
            None => here.iter().map(|c| (c.clone(), c.0.clone())).collect(),
            Some(before) => {
                let Some(was) = before.iter().find(|b| renamed.get(&b.table).unwrap_or(&b.table) == &table) else { continue };
                was.columns
                    .iter()
                    .filter_map(|(c, ty)| {
                        let now = renamed.get(&format!("{table}.{c}")).cloned().unwrap_or(c.clone());
                        here.iter().any(|(n, _)| *n == now).then(|| ((c.clone(), ty.clone()), now))
                    })
                    .collect()
            }
        };
        let columns: Vec<((String, String), String)> = columns.into_iter().filter(|((c, _), _)| !skip.contains(&format!("{table}.{c}"))).collect();
        if columns.is_empty() {
            continue;
        }
        // A value the plan made an array holds it as its one element, and one it took out of an
        // array of one is read as that array; a null stays null.
        let select = columns
            .iter()
            .enumerate()
            .map(|(k, ((_, ty), now))| match here.iter().find(|(n, _)| n == now) {
                Some((_, is)) if is.ends_with("[]") && !ty.ends_with("[]") => format!("case when {now} is null then null when array_length({now}, 1) = 1 and {now}[1] is not null then ({now}[1]::{ty})::text else 'array ' || {now}::text end as v{k}"),
                Some((_, is)) if ty.ends_with("[]") && !is.ends_with("[]") => format!("case when {now} is null then null else (array[{now}]::{ty})::text end as v{k}"),
                _ => format!("({now}::{ty})::text as v{k}"),
            })
            .collect::<Vec<_>>()
            .join(", ");
        // A column whose type has no cast back to the one it had (an enum made another) is read as text.
        let as_text = columns.iter().enumerate().map(|(k, (_, now))| format!("{now}::text as v{k}")).collect::<Vec<_>>().join(", ");
        let read = match db.rows(&format!("select {select} from only {table}")).await {
            Ok(rows) => Ok(rows),
            Err(_) if before.is_some() => db.rows(&format!("select {as_text} from only {table}")).await,
            Err(e) => Err(e),
        };
        let mut rows: Vec<Vec<String>> = match read {
            Ok(rows) => rows.iter().map(|r| (0..columns.len()).map(|k| r.get(&format!("v{k}")).map(String::from).unwrap_or_else(|| "NULL".into())).collect()).collect(),
            Err(e) => vec![vec![format!("unreadable: {e}")]],
        };
        rows.sort();
        out.push(Rows { table, columns: columns.into_iter().map(|(c, _)| c).collect(), rows });
    }
    out
}

/// `before`'s rows read only in the columns `after` has, sorted: what the plan must have kept.
fn kept(before: &Rows, after: &Rows) -> Vec<Vec<String>> {
    let at: Vec<usize> = after.columns.iter().filter_map(|c| before.columns.iter().position(|b| b == c)).collect();
    let mut rows: Vec<Vec<String>> = before.rows.iter().map(|r| at.iter().map(|k| r[*k].clone()).collect()).collect();
    rows.sort();
    rows
}

/// Every table's row count.
async fn counts(db: &mut Db) -> Vec<(String, String)> {
    let tables = db.rows("select format('%I.%I', schemaname, tablename) as t from pg_tables where schemaname not in ('pg_catalog', 'information_schema') order by 1").await.unwrap();
    let mut out = Vec::new();
    for t in tables {
        let n = db.rows(&format!("select count(*) as n from only {}", t.text("t"))).await.unwrap();
        out.push((t.text("t").to_string(), n[0].text("n").to_string()));
    }
    out
}

/// The names a plan gave: each table it moved to another schema (`moved`) or renamed, and each
/// column it renamed, as `schema.table.column` under the table's new name, mapped from the old
/// name to the new.
fn renames(moved: Vec<(String, String)>, statements: &[String]) -> BTreeMap<String, String> {
    static TABLE_RENAME: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r#"(?i)^alter table (\S+) rename to (\S+)$"#).unwrap());
    static COLUMN_RENAME: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r#"(?i)^alter table (\S+) rename column (\S+) to (\S+)$"#).unwrap());
    let mut renamed: BTreeMap<String, String> = moved.into_iter().collect();
    for statement in statements.iter().map(|s| s.trim().trim_end_matches(';')) {
        // The plan names a table of the public schema as the search path finds it.
        let qualified = |name: &str| if name.contains('.') { name.to_string() } else { format!("public.{name}") };
        if let Some(c) = TABLE_RENAME.captures(statement) {
            let old = qualified(&c[1]);
            let schema = old.rsplit_once('.').map(|(s, _)| s.to_string()).unwrap_or_default();
            renamed.insert(old, format!("{schema}.{}", &c[2]));
        } else if let Some(c) = COLUMN_RENAME.captures(statement) {
            let old = qualified(&c[1]);
            let table = renamed.get(&old).cloned().unwrap_or(old);
            renamed.insert(format!("{table}.{}", &c[2]), c[3].to_string());
        }
    }
    renamed
}

/// What a plan did to the rows it was given, by the names it gave: each table whose row count
/// changed, and each whose values changed in the columns it kept.
fn row_problems(before: &[(String, String)], after: &[(String, String)], rows_before: &[Rows], rows_after: &[Rows], renamed: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = Vec::new();
    let lost: Vec<String> = before
        .iter()
        .filter(|(t, n)| {
            let now = renamed.get(t).unwrap_or(t);
            after.iter().any(|(u, m)| u == now && m != n)
        })
        .map(|(t, n)| format!("{t}: {n} rows before"))
        .collect();
    if !lost.is_empty() {
        out.push(format!("rows lost: {}", lost.join(", ")));
    }
    let changed: Vec<String> = rows_before
        .iter()
        .filter_map(|b| {
            let now = renamed.get(&b.table).unwrap_or(&b.table);
            let a = rows_after.iter().find(|a| &a.table == now)?;
            let was = kept(b, a);
            (was != a.rows).then(|| format!("{now}: {was:?} before, {:?} after", a.rows))
        })
        .collect();
    if !changed.is_empty() {
        out.push(format!("values changed: {}", changed.join("; ")));
    }
    out
}

/// Deletes every table's rows.
async fn empty(db: &mut Db) {
    let tables = db.rows("select string_agg(format('%I.%I', schemaname, tablename), ', ') as list from pg_tables where schemaname not in ('pg_catalog', 'information_schema')").await.unwrap();
    if let Some(list) = tables[0].get("list") {
        db.exec(&format!("truncate table {list}")).await.unwrap();
    }
}

/// The lines two databases differ in: the comparator's, and what it does not read.
async fn differences(a: &mut Db, b: &mut Db) -> (Vec<String>, Vec<String>) {
    let (mut only_a, mut only_b) = difference(&catalog(a).await.unwrap(), &catalog(b).await.unwrap());
    let (pa, pb) = (unread(a).await, unread(b).await);
    only_a.extend(pa.iter().filter(|l| !pb.contains(l)).cloned());
    only_b.extend(pb.iter().filter(|l| !pa.contains(l)).cloned());
    (only_a, only_b)
}

/// What the comparator does not read: the privileges of schemas and functions, each with its
/// default where it has none of its own, as a set (the server keeps them in the order they were
/// given), and every object's comment but an identity's sequence's, which it reads by its column.
async fn unread(db: &mut Db) -> Vec<String> {
    let user = r"n.nspname not in ('pg_catalog', 'information_schema') and n.nspname not like 'pg\_%'";
    let member = "exists (select 1 from pg_depend d where d.objid = {}.oid and d.deptype = 'e')";
    let sql = format!(
        "select format('schema %I %s', n.nspname, (select string_agg(a::text, ',' order by a::text) from unnest(coalesce(n.nspacl, acldefault('n', n.nspowner))) a)) as line from pg_namespace n where {user} and not {}
        union all select format('function %s %s', p.oid::regprocedure, (select string_agg(a::text, ',' order by a::text) from unnest(coalesce(p.proacl, acldefault('f', p.proowner))) a)) from pg_proc p join pg_namespace n on n.oid = p.pronamespace where {user} and not {}
        union all select format('comment on %s: %s', pg_describe_object(d.classoid, d.objoid, d.objsubid), d.description) from pg_description d
          where d.objoid >= 16384 and not exists (select 1 from pg_depend e where e.classid = d.classoid and e.objid = d.objoid and e.deptype = 'e')
            and not exists (select 1 from pg_depend e join pg_class s on s.oid = e.objid where e.classid = d.classoid and e.objid = d.objoid and e.deptype = 'i' and s.relkind = 'S')
        order by 1",
        member.replace("{}", "n"),
        member.replace("{}", "p")
    );
    db.rows(&sql).await.unwrap().iter().map(|r| r.text("line").to_string()).collect()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// Takes `db` to `target` as the corpus's forward leg does: a moved table first, then the plan in
/// schema.sql's style, as its files. Gives the statements, the tables moved to another schema, and
/// the statement that failed.
async fn apply(db: &mut Db, target: &diff::Schema, alterer: &diff::postgres::PostgresAlterer, stated: &[(String, String)]) -> (Vec<String>, Vec<(String, String)>, Option<String>) {
    let current = diff::postgres::read(db).await.unwrap();
    let moved = diff::postgres::moved(&current, target);
    let mut moves = diff::postgres::moves(&current, target);
    diff::postgres::style_statements(db, &mut moves, &target.verbatim).await.unwrap();
    let mut failed = None;
    for s in &moves {
        if let Err(e) = db.exec(s).await {
            failed = Some(format!("{s}: {e}"));
        }
    }
    let mut plan = diff::plan_with(&diff::postgres::read(db).await.unwrap(), target, alterer, stated, &Default::default());
    diff::postgres::style(db, &mut plan, &target.verbatim).await.unwrap();
    let existing = locks::existing(db).await.unwrap();
    if failed.is_none() {
        failed = run_files(db, &files_of(&plan, &existing)).await;
    }
    (moves.into_iter().chain(plan.statements).collect(), moved, failed)
}

/// Takes `db`, with its rows, to `target` as `apply` does, and says how it fell short of `like`, a
/// database built as `target`: the statement that failed, each line the two differ in, the rows and
/// values it changed, and what a second plan would still run. Empty where it reached it.
async fn leg(db: &mut Db, target: &diff::Schema, like: &mut Db, alterer: &diff::postgres::PostgresAlterer, skip: &[String], stated: &[(String, String)]) -> Vec<String> {
    let before = counts(db).await;
    let rows_before = values(db, None, &Default::default(), skip).await;
    let (statements, moved, failed) = apply(db, target, alterer, stated).await;
    let mut lines: Vec<String> = failed.iter().map(|f| format!("the plan failed at {f}")).collect();
    let (only_a, only_b) = differences(db, like).await;
    lines.extend(only_a.iter().map(|l| format!("- {l}")).chain(only_b.iter().map(|l| format!("+ {l}"))));
    let renamed = renames(moved, &statements);
    let rows_after = values(db, Some(&rows_before), &renamed, skip).await;
    lines.extend(row_problems(&before, &counts(db).await, &rows_before, &rows_after, &renamed));
    if failed.is_none() && only_a.is_empty() && only_b.is_empty() {
        lines.extend(again(db, target, alterer).await.into_iter().map(|s| format!("again: {s}")));
    }
    if !lines.is_empty() {
        lines.push(format!("plan:\n{}", statements.iter().map(|s| format!("  {s}")).collect::<Vec<_>>().join("\n")));
    }
    lines
}

/// The plan as the files `reylo migrate new` writes: one, or several in the lock-safe shape or
/// where the plan commits partway.
fn files_of(plan: &diff::Plan, existing: &locks::Existing) -> Vec<String> {
    match locks::lock_safe(plan, existing) {
        Some(files) => locks::file_texts(plan, &files),
        None => vec![plan.runnable().map(|s| format!("{};", s.trim_end())).collect::<Vec<_>>().join("\n")],
    }
}

/// Runs files as a deploy runs them: each in a transaction of its own, but one that can't run in a
/// transaction (an index built concurrently). The file that failed, and why.
async fn run_files(db: &mut Db, files: &[String]) -> Option<String> {
    for file in files {
        let sql = if runs_alone(file, Dialect::Postgres) { file.clone() } else { format!("begin;\n{file}\ncommit;") };
        if let Err(e) = db.exec(&sql).await {
            let _ = db.exec("rollback").await;
            return Some(format!("{file}: {e}"));
        }
    }
    None
}

/// What a second plan from `db` to `target` runs: nothing, after a plan that reached it.
async fn again(db: &mut Db, target: &diff::Schema, alterer: &diff::postgres::PostgresAlterer) -> Vec<String> {
    let mut plan = diff::plan(&diff::postgres::read(db).await.unwrap(), target, alterer);
    diff::postgres::style(db, &mut plan, &target.verbatim).await.unwrap();
    plan.runnable().cloned().collect()
}

/// How many of a corpus's cases run at once. Each builds databases of its own, so they run side by
/// side, and the time goes to the server rather than to waiting on it.
const AT_ONCE: usize = 8;

/// Runs `each` over the cases, `AT_ONCE` at a time, and gives what each gave, in the cases' order. They
/// share this thread, since a plan's alterer keeps state as it plans, and the server does their work side
/// by side. A case that panics panics the test with its own message.
async fn side_by_side<T: 'static, F: Future<Output = T> + 'static>(cases: Vec<PathBuf>, each: impl Fn(usize, PathBuf) -> F) -> Vec<T> {
    let limit = Arc::new(Semaphore::new(AT_ONCE));
    let local = LocalSet::new();
    local
        .run_until(async {
            let mut running = JoinSet::new();
            for (n, case) in cases.into_iter().enumerate() {
                let permit = limit.clone().acquire_owned().await.unwrap();
                let case = each(n, case);
                running.spawn_local(async move {
                    let out = case.await;
                    drop(permit);
                    (n, out)
                });
            }
            let mut out = Vec::new();
            while let Some(done) = running.join_next().await {
                out.push(done.unwrap_or_else(|e| std::panic::resume_unwind(e.into_panic())));
            }
            out.sort_by_key(|(n, _)| *n);
            out.into_iter().map(|(_, t)| t).collect()
        })
        .await
}

#[tokio::test(flavor = "current_thread")]
async fn postgres() {
    let Ok(base) = std::env::var("REYLO_TEST_PG") else {
        eprintln!("skipped: REYLO_TEST_PG is not set");
        return;
    };
    let here = std::env::temp_dir();
    let mut admin = Db::connect(&base, &here).await.unwrap();
    let version: i64 = admin.rows("select current_setting('server_version_num') as v").await.unwrap()[0].text("v").parse().unwrap();
    let bless = std::env::var("REYLO_BLESS").is_ok();
    let cases = cases("postgres");
    // What the cases need of the server itself, such as a role, made before any of them runs.
    for case in &cases {
        let name = case.file_name().unwrap().to_string_lossy().into_owned();
        admin.exec(&read(&case.join("server.sql"))).await.unwrap_or_else(|e| panic!("{name}: server.sql: {e}"));
    }
    admin.close().await;
    let failures: Vec<String> = side_by_side(cases, |n, case| postgres_case(n, case, base.clone(), version, bless)).await.into_iter().flatten().collect();
    assert!(failures.is_empty(), "{} cases failed:\n\n{}", failures.len(), failures.join("\n\n"));
}

/// One case of the corpus, on databases of its own and with an alterer of its own, which keeps the types of
/// the schemas it plans between: how it failed, if it did.
async fn postgres_case(n: usize, case: PathBuf, base: String, version: i64, bless: bool) -> Option<String> {
    let here = std::env::temp_dir();
    let mut admin = Db::connect(&base, &here).await.unwrap();
    let alterer = diff::postgres::PostgresAlterer::read(&mut admin, version).await.unwrap();
    let name = case.file_name().unwrap().to_string_lossy().into_owned();
    let (a, b) = (format!("diff_{}_{n}_a", std::process::id()), format!("diff_{}_{n}_b", std::process::id()));
    for db in [&a, &b] {
        admin.exec(&format!("drop database if exists {db} with (force)")).await.unwrap();
        admin.exec(&format!("create database {db}")).await.unwrap();
    }
    let mut from = Db::connect(&with_database(&base, &a), &here).await.unwrap();
    let mut to = Db::connect(&with_database(&base, &b), &here).await.unwrap();
    from.exec(&read(&case.join("v1.sql"))).await.unwrap_or_else(|e| panic!("{name}: v1.sql: {e}"));
    from.exec(&read(&case.join("seed.sql"))).await.unwrap_or_else(|e| panic!("{name}: seed.sql: {e}"));
    to.exec(&read(&case.join("v2.sql"))).await.unwrap_or_else(|e| panic!("{name}: v2.sql: {e}"));
    let before = counts(&mut from).await;
    // A column whose values the change itself rewrites (a composite type given an attribute
    // prints each value with one more field), as `table.column`, one to a line.
    let skip: Vec<String> = read(&case.join("changes.txt")).lines().filter_map(|l| l.split_whitespace().next()).map(String::from).collect();
    let rows_before = values(&mut from, None, &Default::default(), &skip).await;
    // The target's objects are created from the text v2.sql declares them with, as
    // `reylo migrate new` creates them from schema.sql's.
    let mut target = diff::postgres::read(&mut to).await.unwrap();
    diff::postgres::declare(&mut to, &mut target, &read(&case.join("v2.sql"))).await.unwrap();
    // A table moved to another schema is moved first, and the plan read from there: a moved
    // table keeps its rows under its new name.
    let current = diff::postgres::read(&mut from).await.unwrap();
    let mut moves = diff::postgres::moves(&current, &target);
    diff::postgres::style_statements(&mut from, &mut moves, &target.verbatim).await.unwrap();
    let mut failed = None;
    for s in &moves {
        if let Err(e) = from.exec(s).await {
            failed = Some(format!("{s}: {e}"));
        }
    }
    let stated: Vec<(String, String)> = read(&case.join("renames.txt")).lines().filter_map(|l| l.split_once(" -> ")).map(|(a, b)| (a.trim().to_string(), b.trim().to_string())).collect();
    let back_stated: Vec<(String, String)> = stated.iter().map(|(a, b)| (b.clone(), a.clone())).collect();
    let mut plan = diff::plan_with(&diff::postgres::read(&mut from).await.unwrap(), &target, &alterer, &stated, &Default::default());
    // Written as `create` writes it, in schema.sql's style and in the lock-safe shape where a
    // statement would block writes to a table with rows while it reads them all, and run as
    // written: each file in a transaction of its own, but an index built concurrently.
    diff::postgres::style(&mut from, &mut plan, &target.verbatim).await.unwrap();
    let existing = locks::existing(&mut from).await.unwrap();
    let files = files_of(&plan, &existing);
    if failed.is_none() {
        failed = run_files(&mut from, &files).await;
    }
    let split = locks::lock_safe(&plan, &existing).is_some();
    plan.statements.splice(0..0, moves.clone());
    // Several files show one after another, each under a line naming it.
    let text = if split && files.len() > 1 {
        let mut out = moves.iter().map(|m| format!("{m};\n")).collect::<String>();
        for (k, file) in files.iter().enumerate() {
            out.push_str(&format!("-- file {} of {}\n{file}", k + 1, files.len()));
        }
        out
    } else if split {
        moves.iter().map(|m| format!("{m};\n")).collect::<String>() + &files[0]
    } else {
        plan.sql()
    };
    let (only_a, only_b) = differences(&mut from, &mut to).await;
    // Each table's values, under the names the plan gave it and its columns, as their types were.
    let renamed = renames(diff::postgres::moved(&current, &target), &plan.statements);
    let rows_after = values(&mut from, Some(&rows_before), &renamed, &skip).await;
    let rows = row_problems(&before, &counts(&mut from).await, &rows_before, &rows_after, &renamed);
    let check = read(&case.join("check.sql"));
    let checked = if failed.is_none() && !check.is_empty() { from.exec(&check).await.err() } else { None };
    let expected = case.join("plan.sql");
    if bless {
        std::fs::write(&expected, &text).unwrap();
    }
    let mut problems = Vec::new();
    if let Some(f) = &failed {
        problems.push(format!("the plan failed at {f}"));
    }
    if !only_a.is_empty() || !only_b.is_empty() {
        problems.push(format!("after the plan the database differs from v2:\n{}", only_a.iter().map(|l| format!("  - {l}")).chain(only_b.iter().map(|l| format!("  + {l}"))).collect::<Vec<_>>().join("\n")));
    }
    problems.extend(rows);
    if let Some(e) = checked {
        problems.push(format!("check.sql failed after the plan: {e}"));
    }
    if !bless && read(&expected) != text {
        problems.push(format!("the plan is not plan.sql's (REYLO_BLESS=1 writes it):\n{text}"));
    }
    // Planned again, a database the plan took to the target needs nothing more.
    let reached = failed.is_none() && only_a.is_empty() && only_b.is_empty();
    if reached {
        let more = again(&mut from, &target, &alterer).await;
        if !more.is_empty() {
            problems.push(format!("after the plan, the plan again is not empty:\n{}", more.join(";\n")));
        }
    }
    // Then back to v1 with the rows the plan kept, as a rewind takes a database back, which
    // takes the opposite path through each change, and up to v2 again, unless the case says
    // why it goes one way only.
    let c = format!("diff_{}_{n}_c", std::process::id());
    if reached && read(&case.join("one-way.txt")).trim().is_empty() {
        admin.exec(&format!("drop database if exists {c} with (force)")).await.unwrap();
        admin.exec(&format!("create database {c}")).await.unwrap();
        let mut first = Db::connect(&with_database(&base, &c), &here).await.unwrap();
        first.exec(&read(&case.join("v1.sql"))).await.unwrap_or_else(|e| panic!("{name}: v1.sql: {e}"));
        let mut origin = diff::postgres::read(&mut first).await.unwrap();
        diff::postgres::declare(&mut first, &mut origin, &read(&case.join("v1.sql"))).await.unwrap();
        // A case whose way back can't hold the rows the plan left (a not-null column made again
        // with no value for them) names the error in `back-fails.txt`: the way back must fail
        // with it and change nothing, and the round trip then runs without the rows.
        let back_fails = read(&case.join("back-fails.txt")).trim().to_string();
        let mut ready = true;
        if !back_fails.is_empty() {
            let (held, valued) = (counts(&mut from).await, values(&mut from, None, &Default::default(), &skip).await);
            let (_, _, failed) = apply(&mut from, &origin, &alterer, &back_stated).await;
            let (only_a, only_b) = differences(&mut from, &mut to).await;
            let refused = match failed {
                Some(f) if f.contains(&back_fails) => None,
                Some(f) => Some(format!("the way back failed otherwise than back-fails.txt says: {f}")),
                None => Some(format!("the way back ran, where back-fails.txt says it fails with {back_fails}")),
            };
            let same = only_a.is_empty() && only_b.is_empty() && counts(&mut from).await == held && values(&mut from, None, &Default::default(), &skip).await == valued;
            let changed = (!same).then(|| "the way back that failed changed the database or its rows".to_string());
            ready = refused.is_none() && changed.is_none();
            problems.extend(refused.into_iter().chain(changed));
            empty(&mut from).await;
        }
        let indent = |lines: Vec<String>| lines.iter().map(|l| format!("  {}", l.replace('\n', "\n  "))).collect::<Vec<_>>().join("\n");
        let back = if ready { leg(&mut from, &origin, &mut first, &alterer, &skip, &back_stated).await } else { vec![] };
        if !back.is_empty() {
            problems.push(format!("back from v2 to v1:\n{}", indent(back)));
        } else if ready {
            let up = leg(&mut from, &target, &mut to, &alterer, &skip, &stated).await;
            if !up.is_empty() {
                problems.push(format!("up from v1 to v2 again:\n{}", indent(up)));
            }
        }
        first.close().await;
    }
    let failure = (!problems.is_empty()).then(|| format!("{name}:\n{}\nplan:\n{text}", problems.join("\n")));
    from.close().await;
    to.close().await;
    for db in [&a, &b, &c] {
        admin.exec(&format!("drop database if exists {db} with (force)")).await.unwrap();
    }
    admin.close().await;
    failure
}

/// Every Postgres schema the oracle's cases set up (`oracle/cases/<case>/setup.sql`), built from an
/// empty database by its plan, and dropped back to an empty one by the plan the other way: each
/// direction must end with the other side's catalog.
#[tokio::test(flavor = "current_thread")]
async fn postgres_oracle_schemas() {
    let Ok(base) = std::env::var("REYLO_TEST_PG") else {
        eprintln!("skipped: REYLO_TEST_PG is not set");
        return;
    };
    let here = std::env::temp_dir();
    let mut admin = Db::connect(&base, &here).await.unwrap();
    let version: i64 = admin.rows("select current_setting('server_version_num') as v").await.unwrap()[0].text("v").parse().unwrap();
    admin.close().await;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../oracle/cases");
    let mut cases: Vec<PathBuf> = std::fs::read_dir(&root).unwrap().map(|e| e.unwrap().path()).filter(|p| p.join("setup.sql").exists() && !p.join("dialect").exists()).collect();
    cases.sort();
    if let Ok(only) = std::env::var("REYLO_CASE") {
        cases.retain(|p| p.file_name().is_some_and(|n| n.to_string_lossy().contains(&only)));
    }
    let total = cases.len();
    let mut outcomes = side_by_side(cases.clone(), |n, case| oracle_schema(n, case, base.clone(), version)).await;
    // A schema that could not be set up beside the others is set up again alone before it counts as one
    // that can't be set up here, which fails nothing: so that running side by side can't drop one.
    for (n, case) in cases.into_iter().enumerate() {
        if outcomes[n].skipped.is_some() {
            outcomes[n] = oracle_schema(n, case, base.clone(), version).await;
        }
    }
    let (mut failures, mut skipped, mut unmade) = (Vec::new(), Vec::new(), Vec::new());
    for o in outcomes {
        failures.extend(o.failure);
        skipped.extend(o.skipped);
        unmade.extend(o.unmade);
    }
    let passed = total - failures.len() - skipped.len();
    eprintln!("{passed} schemas planned both ways; {} could not be set up here:\n{}", skipped.len(), skipped.join("\n"));
    eprintln!("{} indexes the plans can't make again:\n{}", unmade.len(), unmade.join("\n"));
    assert!(failures.is_empty(), "{} of {} schemas failed:\n\n{}", failures.len(), total, failures.join("\n\n"));
}

/// What one oracle schema came to: how it failed, why it could not be set up here, and the indexes
/// its plans can't make again.
struct Planned {
    failure: Option<String>,
    skipped: Option<String>,
    unmade: Vec<String>,
}

/// One oracle case's schema, planned both ways on databases of its own, with an alterer of its own.
async fn oracle_schema(n: usize, case: PathBuf, base: String, version: i64) -> Planned {
    let here = std::env::temp_dir();
    let mut admin = Db::connect(&base, &here).await.unwrap();
    let alterer = diff::postgres::PostgresAlterer::read(&mut admin, version).await.unwrap();
    let (mut failure, mut skipped, mut unmade) = (None, None, Vec::new());
    let name = case.file_name().unwrap().to_string_lossy().into_owned();
    let (a, b, e) = (format!("odiff_{}_{n}_a", std::process::id()), format!("odiff_{}_{n}_b", std::process::id()), format!("odiff_{}_{n}_e", std::process::id()));
    for db in [&a, &b, &e] {
        admin.exec(&format!("drop database if exists {db} with (force)")).await.unwrap();
        admin.exec(&format!("create database {db}")).await.unwrap();
    }
    let mut empty = Db::connect(&with_database(&base, &a), &here).await.unwrap();
    let mut full = Db::connect(&with_database(&base, &b), &here).await.unwrap();
    let mut blank = Db::connect(&with_database(&base, &e), &here).await.unwrap();
    if let Err(err) = full.exec(&read(&case.join("setup.sql"))).await {
        skipped = Some(format!("{name}: {err}"));
    } else {
        let mut problems = Vec::new();
        for direction in ["from empty", "to empty"] {
            let (from, to) = if direction == "from empty" { (&mut empty, &mut full) } else { (&mut full, &mut blank) };
            let label = direction;
            let mut target = diff::postgres::read(to).await.unwrap();
            if direction == "from empty" {
                diff::postgres::declare(to, &mut target, &read(&case.join("setup.sql"))).await.unwrap();
            }
            let mut plan = diff::plan(&diff::postgres::read(from).await.unwrap(), &target, &alterer);
            diff::postgres::style(from, &mut plan, &target.verbatim).await.unwrap();
            // One case's plans are shown, to be read.
            if std::env::var("REYLO_CASE").is_ok() {
                eprintln!("{name}, {direction}:\n{}", plan.sql());
            }
            let mut failed = None;
            for s in plan.runnable() {
                if let Err(err) = from.exec(s).await {
                    failed = Some(format!("{s}: {err}"));
                    break;
                }
            }
            let (mut only_a, mut only_b) = difference(&catalog(from).await.unwrap(), &catalog(to).await.unwrap());
            // An index the plan says it can't make again is missing from the plan's side, and
            // only it: one made by a cast since replaced, which it refuses rather than make
            // another way.
            for (id, why) in &plan.unmakeable {
                let made = format!(" INDEX {} ON ", reylo_migrate::sql::last_written(id.trim_start_matches("index ")));
                only_b.retain(|l| !(l.starts_with("index ") && l.contains(&made)));
                unmade.push(format!("{name}: {id}: {why}"));
            }
            let (pa, pb) = (unread(from).await, unread(to).await);
            only_a.extend(pa.iter().filter(|l| !pb.contains(l)).cloned());
            only_b.extend(pb.iter().filter(|l| !pa.contains(l)).cloned());
            if failed.is_some() || !only_a.is_empty() || !only_b.is_empty() {
                let mut lines: Vec<String> = failed.into_iter().map(|f| format!("  failed at {f}")).collect();
                lines.extend(only_a.iter().take(8).map(|l| format!("  - {l}")));
                lines.extend(only_b.iter().take(8).map(|l| format!("  + {l}")));
                problems.push(format!("{label}:\n{}", lines.join("\n")));
            }
        }
        if !problems.is_empty() {
            failure = Some(format!("{name}: {}", problems.join("\n")));
        }
    }
    for db in [empty, full, blank] {
        db.close().await;
    }
    for db in [&a, &b, &e] {
        admin.exec(&format!("drop database if exists {db} with (force)")).await.unwrap();
    }
    admin.close().await;
    Planned { failure, skipped, unmade }
}
