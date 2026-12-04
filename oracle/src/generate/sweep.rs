//! The NULL sweep: every built-in function and operator of a dialect, with each argument NULL or
//! one of a few values of its type, checked against the nullability the engine claims.
//!
//! The functions come from the server's own catalog, so none is left out by hand: Postgres's
//! `pg_proc` and `pg_operator` (those that are immutable or stable, take one to three arguments of
//! a type below and return one value), SQLite's `PRAGMA function_list` (libSQL's own, with the
//! extensions it loads, for `--sweep libsql`), ClickHouse's
//! `system.functions`, and for MySQL, which has no such catalog, the names of its help tables,
//! each tried with each number of arguments the server prepares it with.
//!
//! Each type has two tables of one column: `n<i>`, NOT NULL, and `z<i>`, which also holds a NULL.
//! Both hold the values below, the values the functions branch on (zero, the ends of a range, the
//! empty text and array, a JSON null, infinity), and the seeding adds its own edge values. A call
//! reads each argument from one of them, crossed: `SELECT f(a0.v, a1.v) AS r FROM n0 AS a0 CROSS
//! JOIN z3 AS a1`, so that every pair of values meets. Each argument is read from either table,
//! every combination for up to two arguments; for three, the NOT NULL tables alone, each one
//! nullable in turn, and all three nullable. Every statement is then checked as a generated
//! statement is, and where one returns a NULL its column was typed against, the first row of its
//! arguments that gives the NULL is found and shown. One value that makes a call fail fails the
//! whole statement, as a zero divisor does on Postgres, so a statement whose every run on the
//! seeded tables failed runs again with its nullable arguments reading only their NULL.
//!
//! A catalog may hold more calls than a run has minutes for (MySQL's does). With `--minutes`, a run
//! starts at the case its seed picks and goes round, so that runs on other seeds sweep the rest.

use super::{write_case, Options, Servers, Target};
use super::sql::Dialect;
use std::collections::BTreeMap;
use std::process::ExitCode;
use std::time::Instant;

/// A type the sweep has tables of, and the values it puts in them.
struct SweepType {
    sql: &'static str,
    values: &'static [&'static str],
}

const fn st(sql: &'static str, values: &'static [&'static str]) -> SweepType {
    SweepType { sql, values }
}

const POSTGRES: &[SweepType] = &[
    st("int2", &["0", "1", "-1", "32767", "-32768"]),
    st("int4", &["0", "1", "-1", "2147483647", "-2147483648"]),
    st("int8", &["0", "1", "-1", "9223372036854775807", "-9223372036854775808"]),
    st("numeric", &["0", "1.5", "-1", "'NaN'", "'Infinity'", "1e-20"]),
    st("float4", &["0", "1.5", "-1", "'NaN'", "'Infinity'", "'-Infinity'"]),
    st("float8", &["0", "1.5", "-1", "'NaN'", "'Infinity'", "'-Infinity'", "1e308"]),
    st("text", &["''", "'a'", "'A b'", "'{\"a\": 1}'", "'1'", "'a,b'", "'2024-01-02'"]),
    st("varchar", &["''", "'a'"]),
    st("bpchar", &["''", "'ab'"]),
    st("bool", &["true", "false"]),
    st("date", &["'2024-01-02'", "'1970-01-01'", "'infinity'", "'-infinity'"]),
    st("time", &["'00:00'", "'23:59:59.999999'", "'24:00'"]),
    st("timetz", &["'00:00+00'", "'12:00-05'"]),
    st("timestamp", &["'2024-01-02 03:04:05'", "'infinity'", "'-infinity'", "'1970-01-01'"]),
    st("timestamptz", &["'2024-01-02 03:04:05+00'", "'infinity'", "'-infinity'"]),
    st("interval", &["'0'", "'1 day'", "'-1 mon'", "'1 year 2 mons 3 days 04:05:06'", "'infinity'"]),
    st("json", &["'{}'", "'[]'", "'null'", "'{\"a\": 1}'", "'[1, null]'", "'\"x\"'", "'1'"]),
    st("jsonb", &["'{}'", "'[]'", "'null'", "'{\"a\": 1}'", "'[1, null]'", "'\"x\"'", "'1'", "'{\"a\": {\"b\": null}}'"]),
    st("uuid", &["'00000000-0000-0000-0000-000000000000'", "'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11'"]),
    st("bytea", &["'\\x'", "'\\x00ff'"]),
    st("inet", &["'127.0.0.1'", "'::1'", "'10.0.0.0/8'"]),
    st("cidr", &["'10.0.0.0/8'", "'::/0'"]),
    st("macaddr", &["'08:00:2b:01:02:03'"]),
    st("money", &["0", "1.5", "-1"]),
    st("varbit", &["B''", "B'101'"]),
    st("int4[]", &["'{}'", "'{1,2}'", "'{NULL}'", "'{{1,2},{3,4}}'", "'[0:1]={1,2}'"]),
    st("text[]", &["'{}'", "'{a,b}'", "'{NULL}'", "'{\"\"}'"]),
    st("int8[]", &["'{}'", "'{1}'"]),
    st("int4range", &["'empty'", "'[1,3)'", "'(,)'", "'[1,)'"]),
    st("numrange", &["'empty'", "'[1.5,3)'", "'(,)'"]),
    st("daterange", &["'empty'", "'[2024-01-01,2024-02-01)'", "'(,)'"]),
    st("tstzrange", &["'empty'", "'[2024-01-01,)'"]),
    st("int4multirange", &["'{}'", "'{[1,3), [5,6)}'"]),
    st("tsvector", &["''", "'a b'"]),
    st("tsquery", &["'a'", "'a & b'"]),
    st("point", &["'(0,0)'", "'(1,2)'"]),
    st("box", &["'(0,0),(1,1)'"]),
    st("name", &["''", "'a'"]),
    st("\"char\"", &["'a'"]),
    st("mood", &["'a'", "'c'"]),
    st("jsonpath", &["'$'", "'$.a'", "'$[*]'", "'strict $.a'"]),
    st("bit", &["B'0'", "B'1'"]),
    st("int8range", &["'empty'", "'[1,3)'", "'(,)'"]),
    st("tsrange", &["'empty'", "'[2024-01-01,)'"]),
    st("numeric[]", &["'{}'", "'{1.5,NULL}'"]),
];

const MYSQL: &[SweepType] = &[
    st("int", &["0", "1", "-1", "2147483647", "-2147483648"]),
    st("bigint", &["0", "-1", "9223372036854775807"]),
    st("bigint unsigned", &["0", "18446744073709551615"]),
    st("decimal(10,2)", &["0", "1.5", "-1"]),
    st("double", &["0", "1.5", "-1", "1e308"]),
    st("varchar(20)", &["''", "'a'", "'A b'", "'1'", "'2024-01-02'", "'{\"a\": 1}'", "'a,b'"]),
    st("date", &["'2024-01-02'", "'1970-01-01'", "'9999-12-31'"]),
    st("datetime(6)", &["'2024-01-02 03:04:05'", "'1970-01-01 00:00:00'", "'9999-12-31 23:59:59.999999'"]),
    st("time", &["'00:00:00'", "'-838:59:59'", "'838:59:59'"]),
    st("json", &["'{}'", "'[]'", "'null'", "'{\"a\": 1}'", "'[1, null]'", "'\"x\"'"]),
    st("varbinary(8)", &["''", "X'00FF'"]),
    st("year", &["1970", "2024"]),
    st("enum('a','b')", &["'a'", "'b'"]),
];

const SQLITE: &[SweepType] = &[
    st("INTEGER", &["0", "1", "-1", "9223372036854775807", "-9223372036854775808", "2"]),
    st("REAL", &["0.0", "1.5", "-1.5", "1e308", "-0.0"]),
    st("TEXT", &["''", "'a'", "'A b'", "'1'", "'2024-01-02'", "'{\"a\":1}'", "'[1,null]'", "'x'"]),
    st("BLOB", &["X''", "X'00'", "X'0102'"]),
    st("ANY", &["0", "1.5", "''", "'a'", "X'00'", "'{\"a\":1}'", "'2024-01-02'"]),
];

const CLICKHOUSE: &[SweepType] = &[
    st("Int32", &["0", "1", "-1", "2147483647", "-2147483648"]),
    st("Int64", &["0", "-1", "9223372036854775807"]),
    st("UInt8", &["0", "255"]),
    st("Float64", &["0", "1.5", "-1", "nan", "inf"]),
    st("Decimal(18, 4)", &["0", "1.5", "-1"]),
    st("String", &["''", "'a'", "'A b'", "'1'", "'2024-01-02'", "'{\"a\":1}'"]),
    st("Date", &["'2024-01-02'", "'1970-01-01'"]),
    st("DateTime", &["'2024-01-02 03:04:05'", "'1970-01-01 00:00:00'"]),
    st("UUID", &["'00000000-0000-0000-0000-000000000000'"]),
    st("Bool", &["true", "false"]),
];

fn types_of(dialect: Dialect) -> &'static [SweepType] {
    match dialect {
        Dialect::Postgres => POSTGRES,
        Dialect::Mysql => MYSQL,
        Dialect::Sqlite => SQLITE,
        Dialect::Clickhouse => CLICKHOUSE,
    }
}

/// A call the sweep makes: what it shows, its text with `{0}`, `{1}`… for its arguments, and the
/// type of each argument, an index into the dialect's types.
#[derive(Clone)]
struct Call {
    label: String,
    template: String,
    args: Vec<usize>,
}

/// The setup: two tables of each type, `n<i>` NOT NULL and `z<i>` with a NULL too, each holding the type's values.
fn setup(dialect: Dialect, types: &[SweepType]) -> String {
    let mut out = String::new();
    if dialect == Dialect::Postgres {
        out.push_str("CREATE TYPE mood AS ENUM ('a', 'b', 'c');\n");
    }
    for (i, t) in types.iter().enumerate() {
        for nullable in [false, true] {
            let name = format!("{}{i}", if nullable { "z" } else { "n" });
            let column = match dialect {
                Dialect::Clickhouse if nullable => format!("v Nullable({})", t.sql),
                Dialect::Clickhouse => format!("v {}", t.sql),
                _ if nullable => format!("v {}", t.sql),
                _ => format!("v {} NOT NULL", t.sql),
            };
            let options = match dialect {
                Dialect::Sqlite => " STRICT",
                Dialect::Clickhouse => " ENGINE = Memory",
                _ => "",
            };
            out.push_str(&format!("CREATE TABLE {name} ({column}){options};\n"));
            let mut values: Vec<String> = t.values.iter().map(|v| format!("({v})")).collect();
            if nullable {
                values.push("(NULL)".into());
            }
            out.push_str(&format!("INSERT INTO {name} (v) VALUES {};\n", values.join(", ")));
        }
    }
    if dialect == Dialect::Clickhouse {
        out = out.trim_end().trim_end_matches(';').to_string() + "\n";
    }
    out
}

/// Which of a call's arguments read from a nullable table: every combination for up to two, and
/// for three the NOT NULL tables, each one nullable in turn, and all three.
fn nullabilities(n: usize) -> Vec<Vec<bool>> {
    if n <= 2 {
        return (0..1u32 << n).map(|m| (0..n).map(|i| m & (1 << i) != 0).collect()).collect();
    }
    let mut out = vec![vec![false; n]];
    for i in 0..n {
        let mut one = vec![false; n];
        one[i] = true;
        out.push(one);
    }
    out.push(vec![true; n]);
    out
}

/// A call over its tables: the statement, and the query that finds the first row of its
/// arguments that gives a NULL. With `nulls`, each argument read from a nullable table reads only
/// its NULL: a value of another row that makes the call fail fails the whole statement, as a zero
/// divisor does on Postgres, and would leave what the call gives for a NULL unchecked.
fn statement(call: &Call, nullable: &[bool], nulls: bool) -> (String, String) {
    let args: Vec<String> = (0..call.args.len()).map(|i| format!("a{i}.v")).collect();
    let mut expr = call.template.clone();
    for (i, a) in args.iter().enumerate() {
        expr = expr.replace(&format!("{{{i}}}"), a);
    }
    let from: Vec<String> = call.args.iter().zip(nullable).enumerate().map(|(i, (t, z))| format!("{}{t} AS a{i}", if *z { "z" } else { "n" })).collect();
    let from = if from.is_empty() { String::new() } else { format!(" FROM {}", from.join(" CROSS JOIN ")) };
    let shown = if args.is_empty() { "1".to_string() } else { args.join(", ") };
    let only: Vec<String> = if nulls { args.iter().zip(nullable).filter(|(_, z)| **z).map(|(a, _)| format!("{a} IS NULL")).collect() } else { Vec::new() };
    let filter = only.iter().map(|c| format!("{c} AND ")).collect::<String>();
    let statement = if only.is_empty() { format!("SELECT {expr} AS r{from}") } else { format!("SELECT {expr} AS r{from} WHERE {}", only.join(" AND ")) };
    (statement, format!("SELECT {shown}{from} WHERE {filter}({expr}) IS NULL LIMIT 1"))
}

/// The calls of the dialect's catalog.
async fn catalog(servers: &mut Servers, target: Target, types: &[SweepType]) -> Result<Vec<Call>, String> {
    let index = |name: &str| types.iter().position(|t| t.sql == name);
    match target.dialect {
        Dialect::Postgres => {
            if servers.postgres.is_none() {
                let url = servers.url.clone().ok_or("the Postgres sweep needs --url (or ORACLE_URL)")?;
                servers.postgres = Some(crate::connect_admin(&url).await?);
            }
            let client = &servers.postgres.as_ref().expect("connected above").0;
            // The type names as `format_type` writes them, which the table above uses.
            let functions = client
                .query(
                    "SELECT p.proname::text, array(SELECT format_type(t, NULL) FROM unnest(p.proargtypes) t)::text[], p.oid::regprocedure::text \
                     FROM pg_proc p WHERE p.pronamespace = 'pg_catalog'::regnamespace AND p.prokind = 'f' AND NOT p.proretset \
                     AND p.provolatile IN ('i', 's') AND p.pronargs BETWEEN 1 AND 3 \
                     AND p.prorettype NOT IN ('internal'::regtype, 'void'::regtype, 'cstring'::regtype, 'trigger'::regtype, 'event_trigger'::regtype, 'language_handler'::regtype, 'fdw_handler'::regtype, 'table_am_handler'::regtype, 'index_am_handler'::regtype, 'tsm_handler'::regtype) \
                     ORDER BY 1, 3",
                    &[],
                )
                .await
                .map_err(|e| e.to_string())?;
            let operators = client
                .query(
                    "SELECT o.oprname::text, CASE WHEN o.oprleft = 0 THEN NULL ELSE format_type(o.oprleft, NULL) END, format_type(o.oprright, NULL), o.oid::regoperator::text \
                     FROM pg_operator o JOIN pg_proc p ON p.oid = o.oprcode WHERE o.oprnamespace = 'pg_catalog'::regnamespace AND p.provolatile IN ('i', 's') AND o.oprright <> 0 ORDER BY 1, 4",
                    &[],
                )
                .await
                .map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            // A polymorphic signature, instantiated with each of these, consistently.
            let instances: [(&str, &str, &str); 2] = [("int4", "int4[]", "int4range"), ("text", "text[]", "int4range")];
            let concrete = |name: &str, inst: (&str, &str, &str)| -> Option<String> {
                Some(match name {
                    "anyelement" | "anynonarray" | "anycompatible" | "anycompatiblenonarray" | "\"any\"" => inst.0.to_string(),
                    "anyarray" | "anycompatiblearray" => inst.1.to_string(),
                    "anyrange" | "anycompatiblerange" => inst.2.to_string(),
                    "anymultirange" | "anycompatiblemultirange" => "int4multirange".to_string(),
                    "anyenum" => "mood".to_string(),
                    "character varying" => "varchar".to_string(),
                    "character" => "bpchar".to_string(),
                    "integer" => "int4".to_string(),
                    "smallint" => "int2".to_string(),
                    "bigint" => "int8".to_string(),
                    "real" => "float4".to_string(),
                    "double precision" => "float8".to_string(),
                    "boolean" => "bool".to_string(),
                    "time without time zone" => "time".to_string(),
                    "time with time zone" => "timetz".to_string(),
                    "timestamp without time zone" => "timestamp".to_string(),
                    "timestamp with time zone" => "timestamptz".to_string(),
                    "bit varying" => "varbit".to_string(),
                    "integer[]" => "int4[]".to_string(),
                    "bigint[]" => "int8[]".to_string(),
                    other => other.to_string(),
                })
            };
            let polymorphic = |args: &[String]| args.iter().any(|a| a.starts_with("any") || a == "\"any\"");
            // The functions taking a type the sweep has no table of, by the first such type.
            let mut skipped: BTreeMap<String, usize> = BTreeMap::new();
            for row in &functions {
                let name: String = row.get(0);
                let args: Vec<String> = row.get(1);
                let label: String = row.get(2);
                let n = args.len();
                let template = format!("pg_catalog.{}({})", quote_pg(&name), (0..n).map(|i| format!("{{{i}}}")).collect::<Vec<_>>().join(", "));
                for inst in if polymorphic(&args) { &instances[..] } else { &instances[..1] } {
                    let resolved: Option<Vec<usize>> = args.iter().map(|a| concrete(a, *inst).and_then(|c| index(&c))).collect();
                    match resolved {
                        Some(resolved) => {
                            let label = if polymorphic(&args) { format!("{label} as {}", inst.0) } else { label.clone() };
                            out.push(Call { label, template: template.clone(), args: resolved });
                        }
                        None => *skipped.entry(args.iter().find(|a| concrete(a, *inst).and_then(|c| index(&c)).is_none()).cloned().unwrap_or_default()).or_default() += 1,
                    }
                }
            }
            for row in &operators {
                let op: String = row.get(0);
                let left: Option<String> = row.get(1);
                let right: String = row.get(2);
                let label: String = row.get(3);
                let sides: Vec<String> = left.iter().cloned().chain([right]).collect();
                for inst in if polymorphic(&sides) { &instances[..] } else { &instances[..1] } {
                    let resolved: Option<Vec<usize>> = sides.iter().map(|a| concrete(a, *inst).and_then(|c| index(&c))).collect();
                    if let Some(resolved) = resolved {
                        let template = if resolved.len() == 2 { format!("({{0}} OPERATOR(pg_catalog.{op}) {{1}})") } else { format!("(OPERATOR(pg_catalog.{op}) {{0}})") };
                        let label = if polymorphic(&sides) { format!("{label} as {}", inst.0) } else { label.clone() };
                        out.push(Call { label, template, args: resolved });
                    }
                }
            }
            if !skipped.is_empty() {
                let listed: Vec<String> = skipped.iter().map(|(t, n)| format!("{n} taking {t}")).collect();
                println!("skipped, for a type the sweep has no table of: {}", listed.join(", "));
            }
            Ok(out)
        }
        Dialect::Sqlite => {
            // The catalog of the engine the statements run on: libSQL's lists its vectors and the
            // sqlean extensions it loads into every connection, which are not built in.
            use crate::seed::SqliteDb;
            use rusqlite::types::Value as V;
            let query = if target.libsql { "SELECT name, narg FROM pragma_function_list WHERE type = 's' AND narg BETWEEN -1 AND 3 ORDER BY 1, 2" } else { "SELECT name, narg FROM pragma_function_list WHERE builtin AND type = 's' AND narg BETWEEN -1 AND 3 ORDER BY 1, 2" };
            let file = std::env::temp_dir().join(format!("reylo-oracle-sweep-catalog-{}.db", std::process::id()));
            let db: Box<dyn SqliteDb> = if target.libsql { Box::new(crate::libsql::Connection::open(&file).map_err(|e| e.to_string())?) } else { Box::new(rusqlite::Connection::open_in_memory().map_err(|e| e.to_string())?) };
            let mut rows: Vec<(String, i64)> = Vec::new();
            let listed = db.each_row(query, &[], &mut |r: &[V]| {
                if let [V::Text(name), V::Integer(narg)] = r {
                    rows.push((name.clone(), *narg));
                }
            });
            rows.dedup();
            let refused = ["load_extension", "fts3_tokenizer"];
            let mut out = Vec::new();
            let typed: Vec<usize> = (0..types.len()).collect();
            for (name, narg) in &rows {
                if refused.contains(&name.as_str()) {
                    continue;
                }
                // A function that takes any number of arguments is tried with one, two and three,
                // each where the engine takes that many: some check their count only as they run,
                // so each is called once with NULLs, and a count it refuses as it runs is left out.
                let arities: Vec<usize> = if *narg < 0 {
                    (1..=3usize)
                        .filter(|&n| {
                            let call = format!("SELECT {name}({})", vec!["NULL"; n].join(", "));
                            match db.each_row(&call, &[], &mut |_| {}) {
                                Err(e) => {
                                    let e = e.to_string().to_lowercase();
                                    !(e.contains("argument") || e.contains("parameter"))
                                }
                                Ok(()) => true,
                            }
                        })
                        .collect()
                } else {
                    vec![*narg as usize]
                };
                for n in arities {
                    let template = format!("{name}({})", (0..n).map(|i| format!("{{{i}}}")).collect::<Vec<_>>().join(", "));
                    for args in type_combinations(&typed, n) {
                        out.push(Call { label: format!("{name}/{n} ({})", args.iter().map(|&a| types[a].sql).collect::<Vec<_>>().join(", ")), template: template.clone(), args });
                    }
                }
            }
            drop(db);
            let _ = std::fs::remove_file(&file);
            listed.map_err(|e| e.to_string())?;
            Ok(out)
        }
        Dialect::Mysql => {
            if servers.mysql.is_none() {
                let url = servers.mysql_url.clone().ok_or("the MySQL sweep needs --mysql-url (or ORACLE_MYSQL_URL)")?;
                servers.mysql = Some(crate::mysql::connect(&url).await?);
            }
            let server = servers.mysql.as_mut().expect("connected above");
            // A topic is a function's name, or its name and FUNCTION where the name is another
            // topic's too (`IF FUNCTION`, beside the `IF` statement's).
            let names = crate::mysql::rows(server, "SELECT DISTINCT regexp_replace(name, ' FUNCTION$', '') FROM mysql.help_topic WHERE name REGEXP '^[A-Z_][A-Z0-9_]*( FUNCTION)?$' ORDER BY 1").await?;
            let refused = ["SLEEP", "BENCHMARK", "GET_LOCK", "RELEASE_LOCK", "RELEASE_ALL_LOCKS", "IS_FREE_LOCK", "IS_USED_LOCK", "LOAD_FILE", "MASTER_POS_WAIT", "SOURCE_POS_WAIT", "WAIT_FOR_EXECUTED_GTID_SET", "WAIT_UNTIL_SQL_THREAD_AFTER_GTIDS", "VALUES", "NAME_CONST", "DEFAULT"];
            let mut out = Vec::new();
            for row in names {
                let name = row[0].clone();
                if refused.contains(&name.as_str()) {
                    continue;
                }
                for n in 1..=3usize {
                    // The server says whether it takes the name with n arguments.
                    let probe = format!("SELECT {name}({})", vec!["?"; n].join(", "));
                    if !crate::mysql::prepares(server, &probe).await {
                        continue;
                    }
                    let template = format!("{name}({})", (0..n).map(|i| format!("{{{i}}}")).collect::<Vec<_>>().join(", "));
                    for args in mysql_combinations(types, n) {
                        out.push(Call { label: format!("{name}/{n} ({})", args.iter().map(|&a| types[a].sql).collect::<Vec<_>>().join(", ")), template: template.clone(), args });
                    }
                }
            }
            Ok(out)
        }
        Dialect::Clickhouse => {
            if servers.clickhouse.is_none() {
                let url = servers.clickhouse_url.clone().ok_or("the ClickHouse sweep needs --clickhouse-url (or ORACLE_CLICKHOUSE_URL)")?;
                servers.clickhouse = Some(crate::clickhouse::connect(&url)?);
            }
            let server = servers.clickhouse.as_ref().expect("connected above");
            let names = crate::clickhouse::rows(server, "SELECT name FROM system.functions WHERE NOT is_aggregate AND alias_to = '' AND name NOT LIKE '\\\\_%' AND name NOT ILIKE '%sleep%' AND name NOT IN ('throwIf', 'file', 'getSetting', 'getServerSetting', 'getMergeTreeSetting', 'joinGet', 'joinGetOrNull', 'dictGet', 'transactionID', 'initializeAggregation', 'runningAccumulate', 'arrayJoin', 'globalIn', 'globalNotIn', 'in', 'notIn', 'nullIn', 'notNullIn') ORDER BY 1")?;
            // The server says which argument types it takes each function with: every type for one
            // argument, and for two every pair of the commonest. A value made at run time, so that
            // the describe folds no constant.
            let typed: Vec<usize> = (0..types.len()).collect();
            let common: Vec<usize> = ["Int32", "String", "Float64", "Date"].iter().filter_map(|t| index(t)).collect();
            let mut out = Vec::new();
            for row in names {
                let name = row[0].clone();
                for n in 1..=2usize {
                    let template = format!("{name}({})", (0..n).map(|i| format!("{{{i}}}")).collect::<Vec<_>>().join(", "));
                    for args in type_combinations(if n == 1 { &typed } else { &common }, n) {
                        let probe = args.iter().enumerate().fold(template.clone(), |t, (i, &a)| t.replace(&format!("{{{i}}}"), &format!("materialize(defaultValueOfTypeName('{}'))", types[a].sql)));
                        if crate::clickhouse::rows(server, &format!("DESCRIBE TABLE (SELECT {probe})")).is_err() {
                            continue;
                        }
                        out.push(Call { label: format!("{name}/{n} ({})", args.iter().map(|&a| types[a].sql).collect::<Vec<_>>().join(", ")), template: template.clone(), args });
                    }
                }
            }
            Ok(out)
        }
    }
}

/// A Postgres function's name, quoted.
fn quote_pg(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// The argument types tried for a function that takes any: each type for one argument; for two,
/// every pair; for three, three of a kind.
fn type_combinations(types: &[usize], n: usize) -> Vec<Vec<usize>> {
    match n {
        0 => vec![Vec::new()],
        1 => types.iter().map(|&t| vec![t]).collect(),
        2 => types.iter().flat_map(|&a| types.iter().map(move |&b| vec![a, b])).collect(),
        _ => types.iter().map(|&t| vec![t; n]).collect(),
    }
}

/// The argument types tried for a MySQL function, which converts nearly any argument and so is
/// prepared with nearly any: each type for one argument; for two, each type twice and each pair of
/// the commonest; for three, the commonest three of a kind.
fn mysql_combinations(types: &[SweepType], n: usize) -> Vec<Vec<usize>> {
    let all: Vec<usize> = (0..types.len()).collect();
    let common: Vec<usize> = ["int", "varchar(20)", "decimal(10,2)", "datetime(6)", "json"].iter().filter_map(|t| types.iter().position(|x| x.sql == *t)).collect();
    match n {
        1 => type_combinations(&all, 1),
        2 => {
            let mut out: Vec<Vec<usize>> = all.iter().map(|&t| vec![t, t]).collect();
            out.extend(common.iter().flat_map(|&a| common.iter().filter(move |&&b| b != a).map(move |&b| vec![a, b])));
            out
        }
        _ => type_combinations(&common, n),
    }
}

/// How many statements one case of the sweep holds: one schema, seeded once, for all of them.
const BATCH: usize = 300;

pub(super) async fn run(servers: &mut Servers, o: &Options) -> ExitCode {
    let target = o.target;
    let types = types_of(target.dialect);
    let started = Instant::now();
    let calls = match catalog(servers, target, types).await {
        Ok(calls) => calls,
        Err(e) => {
            eprintln!("the catalog of {}: {e}", target.name());
            return ExitCode::from(2);
        }
    };
    let setup = setup(target.dialect, types);
    // Each call with each choice of nullable tables.
    let mut statements: Vec<Swept> = Vec::new();
    for call in &calls {
        for nullable in nullabilities(call.args.len()) {
            let (sql, witness) = statement(call, &nullable, false);
            let shown = format!("{} reading {}", call.label, if nullable.is_empty() { "nothing".to_string() } else { nullable.iter().map(|z| if *z { "nullable" } else { "not null" }).collect::<Vec<_>>().join(", ") });
            statements.push(Swept { sql, witness, shown, call: call.clone(), nullable });
        }
    }
    let batches: Vec<&[Swept]> = statements.chunks(BATCH).collect();
    println!("sweeping {} call(s) of {} in {} statement(s), {} case(s) of {BATCH}", calls.len(), target.name(), statements.len(), batches.len());
    // A run that has too few minutes for every case starts where its seed says and goes round, so
    // that runs on other seeds cover the rest.
    let start = (o.seed % batches.len().max(1) as u64) as usize;
    let chosen: Vec<usize> = match o.only {
        Some(k) => vec![k as usize],
        None => (0..batches.len()).map(|i| (start + i) % batches.len()).take(o.cases.map_or(usize::MAX, |n| n as usize)).collect(),
    };
    if o.only.is_none() && o.minutes.is_some() {
        println!("from case {start}, for {} minute(s)", o.minutes.unwrap_or(0));
    }
    let mut sums = Sums::default();
    let mut failures: Vec<Failure> = Vec::new();
    for k in chosen {
        if o.minutes.is_some_and(|m| started.elapsed().as_secs() >= m * 60) {
            println!("stopped after {} minute(s), before case {k}", o.minutes.unwrap_or(0));
            break;
        }
        let Some(batch) = batches.get(k) else { continue };
        let Some(empty_only) = sweep_batch(servers, o, &setup, k, false, batch, &mut sums, &mut failures).await else { return ExitCode::from(2) };
        // A statement whose every run on the seeded tables failed was checked on empty tables
        // alone: it is run again with each argument read from a nullable table reading only its
        // NULL, which a value that fails the call on another row no longer stops.
        let again: Vec<Swept> = empty_only
            .iter()
            .filter(|&&i| batch[i].nullable.contains(&true))
            .map(|&i| {
                let s = &batch[i];
                let (sql, witness) = statement(&s.call, &s.nullable, true);
                Swept { sql, witness, shown: format!("{}, the nullable ones NULL", s.shown), call: s.call.clone(), nullable: s.nullable.clone() }
            })
            .collect();
        sums.empty_only += empty_only.len() - again.len();
        if !again.is_empty() {
            let Some(still) = sweep_batch(servers, o, &setup, k, true, &again, &mut sums, &mut failures).await else { return ExitCode::from(2) };
            sums.empty_only += still.len();
        }
        println!("case {k}: {} statement(s) checked, {} again on their NULL rows alone, {} failure(s) so far", batch.len(), again.len(), failures.len());
    }
    println!("{} statement(s) ran ({} only on empty tables, every run on seeded ones failing), {} the database refused, {} the engine could not analyze, in {:.0?}", sums.ran, sums.empty_only, sums.refused, sums.failed_analyses, started.elapsed());
    if !sums.engine_errors.is_empty() {
        println!("the engine's errors on statements the database took:");
        for (e, (n, sql)) in &sums.engine_errors {
            println!("  {n} × {e}\n      e.g. {sql}");
        }
    }
    println!("{} failure(s)", failures.len() + sums.broken);
    if failures.is_empty() && sums.broken == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// A statement of the sweep: its text, the query that finds the arguments of a NULL it gives, what
/// it shows, and the call and nullable tables it was made from.
struct Swept {
    sql: String,
    witness: String,
    shown: String,
    call: Call,
    nullable: Vec<bool>,
}

/// A statement that failed: what it shows, its text, its problem, and the arguments of the NULL.
struct Failure {
    shown: String,
    sql: String,
    problem: String,
    witness: Option<String>,
}

/// What a sweep counted, for its last lines.
#[derive(Default)]
struct Sums {
    /// The statements that ran on a seeded table.
    ran: usize,
    /// The statements that ran only on empty tables, every run on a seeded one failing.
    empty_only: usize,
    refused: usize,
    failed_analyses: usize,
    /// Failures no statement's: a case whose run failed, a problem of no one statement.
    broken: usize,
    engine_errors: BTreeMap<String, (usize, String)>,
}

/// One case of the sweep checked: its failures added to `failures`, and the indexes of its
/// statements that ran only on empty tables returned. None where its case cannot be written.
#[allow(clippy::too_many_arguments)]
async fn sweep_batch(servers: &mut Servers, o: &Options, setup: &str, k: usize, nulls: bool, batch: &[Swept], sums: &mut Sums, failures: &mut Vec<Failure>) -> Option<Vec<usize>> {
    let target = o.target;
    let files: Vec<(String, String)> = batch.iter().enumerate().map(|(i, s)| (format!("s{i:03}.sql"), s.sql.clone())).collect();
    // A name no saved case has, so that a run whose --out is its scratch directory keeps them.
    let dir = o.work.join(format!("swept_{}_{k}{}", target.name(), if nulls { "_nulls" } else { "" }));
    if let Err(e) = write_case(&dir, target, setup, &files) {
        eprintln!("{e}");
        return None;
    }
    let before = failures.len();
    let checked = match servers.check(target, &dir, &files, o.timeout_ms).await {
        Ok(c) => c,
        Err(e) => {
            // A failure, and the run goes on to the next case.
            println!("FAILED {} --sweep --case {k}: the run failed before its checks: {e}", target.name());
            sums.broken += 1;
            return Some(Vec::new());
        }
    };
    let ran = checked.analyzed.len() - checked.unchecked.len().min(checked.analyzed.len());
    sums.ran += ran - checked.empty_only.len().min(ran);
    sums.refused += checked.refused.len();
    sums.failed_analyses += checked.failed.len();
    for (_, sql, e) in &checked.failed {
        sums.engine_errors.entry(super::error_kind(e)).or_insert((0, sql.clone())).0 += 1;
    }
    let empty_only: Vec<usize> = files.iter().enumerate().filter(|(_, (file, _))| checked.empty_only.iter().any(|(f, _)| f == file)).map(|(i, _)| i).collect();
    // Each failing statement once, with the first of its problems; a NULL the engine typed
    // against gets its witness.
    let mut failing: Vec<(usize, String)> = Vec::new();
    for (i, (file, _)) in files.iter().enumerate() {
        if let Some(p) = checked.problems.iter().find(|p| p.starts_with(&format!("{file}: "))) {
            failing.push((i, p.clone()));
        }
    }
    for p in checked.problems.iter().filter(|p| !files.iter().any(|(f, _)| p.starts_with(&format!("{f}: ")))) {
        println!("FAILED {} --sweep --case {k}: {p}", target.name());
        sums.broken += 1;
    }
    // A NULL in a column typed non-null, as each dialect's checks say it.
    let null = |p: &str| p.contains(" typed non-null is NULL") || p.contains(" holds NULL, typed non-null");
    let witnesses: Vec<String> = failing.iter().filter(|(_, p)| null(p)).map(|(i, _)| batch[*i].witness.clone()).collect();
    let found = if witnesses.is_empty() {
        Ok(Vec::new())
    } else {
        match target.dialect {
            Dialect::Postgres => {
                let (client, config, _) = servers.postgres.as_ref().expect("connected by the check");
                crate::first_rows_postgres(&dir, client, config, &witnesses).await
            }
            Dialect::Sqlite => crate::first_rows_sqlite(&dir, &witnesses),
            Dialect::Mysql => crate::mysql::first_rows(&dir, servers.mysql.as_mut().expect("connected by the check"), &witnesses).await,
            Dialect::Clickhouse => crate::clickhouse::first_rows(&dir, servers.clickhouse.as_mut().expect("connected by the check"), &witnesses),
        }
    };
    let mut found = found.unwrap_or_else(|e| vec![Err(e); witnesses.len()]).into_iter();
    for (i, problem) in failing {
        let Swept { sql, shown, .. } = &batch[i];
        let witness = if null(&problem) {
            match found.next() {
                Some(Ok(Some(row))) => Some(format!("({})", row.join(", "))),
                Some(Ok(None)) | None => None,
                Some(Err(e)) => Some(format!("(the witness query failed: {e})")),
            }
        } else {
            None
        };
        let problem = problem.split_once(": ").map(|(_, p)| p.to_string()).unwrap_or(problem);
        println!("FAILED {} --sweep, case {k}: {shown}: {problem}", target.name());
        println!("    {sql}");
        if let Some(w) = &witness {
            println!("    NULL from {w}");
        }
        failures.push(Failure { shown: shown.clone(), sql: sql.clone(), problem, witness });
    }
    let _ = std::fs::remove_dir_all(&dir);
    // The case's failures written as soon as it is checked, each case to a directory of its own,
    // so that a run stopped later keeps them.
    if failures.len() > before {
        save(o, target, setup, &format!("sweep_{}_{k}{}", target.name(), if nulls { "_nulls" } else { "" }), &failures[before..]);
    }
    Some(empty_only)
}

/// A case's failures, ready for the fix's pull request.
fn save(o: &Options, target: Target, setup: &str, name: &str, failures: &[Failure]) {
    let out = o.out.join(name);
    let files: Vec<(String, String)> = failures.iter().enumerate().map(|(i, f)| (format!("f{i:03}.sql"), f.sql.clone())).collect();
    let header = format!("-- Statements the NULL sweep (reylo-oracle --sweep {}) found failing:\n{}", target.name(), failures.iter().enumerate().map(|(i, f)| format!("-- f{i:03}.sql: {}: {}{}\n", f.shown, f.problem, f.witness.as_ref().map(|w| format!(", NULL from {w}")).unwrap_or_default())).collect::<String>());
    match write_case(&out, target, &format!("{header}{setup}"), &files) {
        Ok(()) => println!("the failing statements are in {}", out.display()),
        Err(e) => eprintln!("{e}"),
    }
}
