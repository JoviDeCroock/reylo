//! Small schemas, and statements over them, drawn for one dialect.
//!
//! Everything is written as text straight from the draw: a schema is a few tables of a few columns
//! (each column's type from its dialect's menu, NOT NULL or not, a default, a generated column, a
//! key, a unique index that may be partial, a CHECK, a foreign key) and a view or two; a statement
//! is a query (joins of every kind, WHERE, GROUP BY and HAVING, DISTINCT, window functions,
//! aggregates, set operations, scalar and EXISTS subqueries, WITH queries, ORDER BY and LIMIT) or
//! a write with what the dialect returns of it. Expressions are drawn by the kind of value they
//! must give ([`Sort`]), so that most statements are ones the database takes; one it refuses is
//! dropped by the caller. The functions each dialect draws from are the ones whose results the
//! engine types: those that may give NULL from values that are not, or an empty set's NULL, or a
//! JSON document's shape.

use super::draw::Draw;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dialect {
    Postgres,
    Mysql,
    Sqlite,
    Clickhouse,
}

impl Dialect {
    pub fn name(self) -> &'static str {
        match self {
            Dialect::Postgres => "postgres",
            Dialect::Mysql => "mysql",
            Dialect::Sqlite => "sqlite",
            Dialect::Clickhouse => "clickhouse",
        }
    }
}

/// The kind of value an expression gives, which decides where it may go.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    Int,
    Dec,
    Float,
    Text,
    Bool,
    Date,
    Stamp,
    Json,
    Bytes,
    IntArray,
    TextArray,
    Enum,
    Uuid,
}

use Sort::*;

impl Sort {
    /// Whether the dialect has values of the sort.
    fn in_dialect(self, dialect: Dialect) -> bool {
        match self {
            IntArray | TextArray => matches!(dialect, Dialect::Postgres | Dialect::Clickhouse),
            Uuid => matches!(dialect, Dialect::Postgres | Dialect::Clickhouse),
            Json | Bytes => dialect != Dialect::Clickhouse,
            _ => true,
        }
    }

    fn numeric(self) -> bool {
        matches!(self, Int | Dec | Float)
    }
}

/// A column's type: its text in the dialect, and its sort.
#[derive(Clone, Copy)]
struct ColType {
    sql: &'static str,
    sort: Sort,
    /// Whether a key or a unique index may hold it.
    keyable: bool,
}

const fn ty(sql: &'static str, sort: Sort, keyable: bool) -> ColType {
    ColType { sql, sort, keyable }
}

const POSTGRES_TYPES: &[ColType] = &[
            ty("int4", Int, true),
            ty("text", Text, true),
            ty("int8", Int, true),
            ty("numeric(10,2)", Dec, true),
            ty("bool", Bool, true),
            ty("varchar(8)", Text, true),
            ty("date", Date, true),
            ty("timestamptz", Stamp, true),
            ty("jsonb", Json, true),
            ty("float8", Float, true),
            ty("int2", Int, true),
            ty("numeric", Dec, true),
            ty("timestamp", Stamp, true),
            ty("json", Json, false),
            ty("int4[]", IntArray, true),
            ty("text[]", TextArray, true),
            ty("mood", Enum, true),
            ty("uuid", Uuid, true),
            ty("bytea", Bytes, true),
            ty("char(3)", Text, true),
            ty("real", Float, true),
            ty("posint", Int, true),
            ty("nntext", Text, true),
];

const MYSQL_TYPES: &[ColType] = &[
            ty("int", Int, true),
            ty("varchar(8)", Text, true),
            ty("bigint", Int, true),
            ty("decimal(10,2)", Dec, true),
            ty("tinyint(1)", Bool, true),
            ty("text", Text, false),
            ty("date", Date, true),
            ty("datetime", Stamp, true),
            ty("json", Json, false),
            ty("double", Float, true),
            ty("int unsigned", Int, true),
            ty("smallint", Int, true),
            ty("timestamp", Stamp, true),
            ty("enum('a','b','c')", Enum, true),
            ty("char(3)", Text, true),
            ty("bigint unsigned", Int, true),
            ty("varbinary(8)", Bytes, true),
            ty("float", Float, true),
            ty("tinyint", Int, true),
            ty("decimal(5,0)", Dec, true),
];

const SQLITE_TYPES: &[ColType] = &[
            ty("INTEGER", Int, true),
            ty("TEXT", Text, true),
            ty("REAL", Float, true),
            ty("BLOB", Bytes, true),
            ty("ANY", Text, true),
];

const CLICKHOUSE_TYPES: &[ColType] = &[
            ty("Int32", Int, true),
            ty("String", Text, true),
            ty("UInt64", Int, true),
            ty("Decimal(18, 4)", Dec, true),
            ty("Bool", Bool, true),
            ty("Date", Date, true),
            ty("DateTime", Stamp, true),
            ty("Float64", Float, true),
            ty("Int64", Int, true),
            ty("UInt8", Int, true),
            ty("LowCardinality(String)", Text, true),
            ty("Enum8('a' = 1, 'b' = 2, 'c' = 3)", Enum, true),
            ty("DateTime64(3)", Stamp, true),
            ty("UUID", Uuid, true),
            ty("Array(Int32)", IntArray, false),
            ty("Array(String)", TextArray, false),
            ty("FixedString(3)", Text, true),
];

/// Each dialect's column types, the commonest first.
fn types(dialect: Dialect) -> &'static [ColType] {
    match dialect {
        Dialect::Postgres => POSTGRES_TYPES,
        Dialect::Mysql => MYSQL_TYPES,
        Dialect::Sqlite => SQLITE_TYPES,
        Dialect::Clickhouse => CLICKHOUSE_TYPES,
    }
}

/// The non-strict SQLite types, which a table that is not STRICT may declare.
const SQLITE_LOOSE: &[ColType] = &[ty("INT", Int, true), ty("TEXT", Text, true), ty("VARCHAR(10)", Text, true), ty("NUMERIC", Dec, true), ty("REAL", Float, true), ty("BOOLEAN", Bool, true), ty("DATE", Date, true), ty("DATETIME", Stamp, true), ty("JSON", Json, true), ty("BLOB", Bytes, true)];

/// What a Postgres schema declares before its tables, which its types name.
const POSTGRES_PREAMBLE: &str = "CREATE TYPE mood AS ENUM ('a', 'b', 'c');\nCREATE DOMAIN posint AS int4 CHECK (VALUE > 0);\nCREATE DOMAIN nntext AS text NOT NULL;\n";

#[derive(Clone, Debug)]
pub struct Column {
    pub name: String,
    pub ty: String,
    pub sort: Sort,
    pub not_null: bool,
    /// Generated from the table's other columns: no write may give it a value.
    pub generated: bool,
    /// Has a default, or is generated: a write may leave it out.
    pub defaulted: bool,
}

#[derive(Clone, Debug)]
pub struct Table {
    pub name: String,
    pub columns: Vec<Column>,
    /// The columns of the primary key.
    pub key: Vec<usize>,
    /// The text of each column, then each constraint, of CREATE TABLE.
    body: Vec<String>,
    options: String,
    /// Statements after CREATE TABLE: indexes, and on ClickHouse the rows.
    after: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct View {
    pub name: String,
    pub columns: Vec<(String, Sort)>,
    sql: String,
}

/// The features a case draws from. Each case leaves a random few out (swarm testing), so that one
/// case leans on outer joins and the next on aggregates, rather than every case being an even mix
/// that seldom stacks one feature deep. Off is the simpler answer, so a shrunk case keeps only the
/// features its failure needs.
#[derive(Clone, Copy, Debug)]
pub struct Features {
    outer: bool,
    aggregate: bool,
    window: bool,
    subquery: bool,
    setop: bool,
    with: bool,
    write: bool,
    json: bool,
    function: bool,
    param: bool,
    null: bool,
    case: bool,
    values: bool,
    table_function: bool,
    lateral: bool,
    grouping_sets: bool,
}

impl Features {
    /// Every feature, for what is drawn before a case's features are.
    const ALL: Features = Features { outer: true, aggregate: true, window: true, subquery: true, setop: true, with: true, write: true, json: true, function: true, param: true, null: true, case: true, values: true, table_function: true, lateral: true, grouping_sets: true };

    fn draw(d: &mut Draw, dialect: Dialect) -> Features {
        let mut on = |percent: u64| d.chance(percent);
        let mut f = Features { outer: on(80), aggregate: on(75), window: on(60), subquery: on(70), setop: on(60), with: on(60), write: on(75), json: on(70), function: on(85), param: on(75), null: on(70), case: on(70), values: on(50), table_function: on(60), lateral: on(50), grouping_sets: on(50) };
        // What a dialect has none of.
        match dialect {
            Dialect::Sqlite => {
                f.lateral = false;
                f.grouping_sets = false;
            }
            Dialect::Clickhouse => {
                f.lateral = false;
                f.values = false;
            }
            _ => {}
        }
        f
    }
}

#[derive(Clone, Debug)]
pub struct Schema {
    pub dialect: Dialect,
    pub tables: Vec<Table>,
    pub views: Vec<View>,
    pub features: Features,
}

impl Schema {
    pub fn setup(&self) -> String {
        let mut out = String::new();
        if self.dialect == Dialect::Postgres {
            out.push_str(POSTGRES_PREAMBLE);
        }
        for t in &self.tables {
            out.push_str(&format!("CREATE TABLE {} ({}){};\n", t.name, t.body.join(", "), t.options));
            for a in &t.after {
                out.push_str(a);
                out.push_str(";\n");
            }
        }
        for v in &self.views {
            out.push_str(&format!("CREATE VIEW {} AS {};\n", v.name, v.sql));
        }
        // ClickHouse's setup is parted at a `;` that ends a line, and its last statement takes none.
        if self.dialect == Dialect::Clickhouse {
            out = format!("{}\n", out.trim_end().trim_end_matches(';'));
        }
        out
    }

    fn sources(&self) -> Vec<Source> {
        let mut out: Vec<Source> = self.tables.iter().map(|t| Source { name: t.name.clone(), columns: t.columns.iter().map(|c| (c.name.clone(), c.sort)).collect() }).collect();
        out.extend(self.views.iter().map(|v| Source { name: v.name.clone(), columns: v.columns.clone() }));
        out
    }
}

/// A relation a FROM may name: a table, a view or a WITH query.
#[derive(Clone, Debug)]
struct Source {
    name: String,
    columns: Vec<(String, Sort)>,
}

/// A relation in scope, by its alias.
#[derive(Clone, Debug)]
struct Rel {
    alias: String,
    columns: Vec<(String, Sort)>,
}

/// Where an expression goes.
#[derive(Clone, Copy)]
struct Cx<'s> {
    scope: &'s [Rel],
    /// In a grouped query, the expressions it groups by, which alone may be read outside an aggregate.
    grouped: Option<&'s [(String, Sort)]>,
    window: bool,
    /// A generated column's or a CHECK's expression: no parameter, subquery or function that is not immutable.
    plain: bool,
    sources: &'s [Source],
}

/// A function of a dialect: what it gives, what it takes, and its text with `{0}`, `{1}`… for its arguments.
struct F(Sort, &'static [Sort], &'static str);

fn functions(dialect: Dialect) -> &'static [F] {
    match dialect {
        Dialect::Postgres => &[
            F(Int, &[Text], "length({0})"),
            F(Int, &[Int], "abs({0})"),
            F(Int, &[Text, Text], "strpos({0}, {1})"),
            F(Int, &[IntArray], "array_length({0}, 1)"),
            F(Int, &[IntArray], "cardinality({0})"),
            F(Int, &[IntArray, Int], "array_position({0}, {1})"),
            F(Int, &[Int, Int], "({0} % {1})"),
            F(Int, &[Int, Int], "greatest({0}, {1})"),
            F(Int, &[Int, Int], "least({0}, {1})"),
            F(Int, &[Date, Date], "({0} - {1})"),
            F(Int, &[Json], "jsonb_array_length({0})"),
            F(Int, &[Int, Text], "num_nulls({0}, {1})"),
            F(Int, &[Stamp], "CAST(extract(year FROM {0}) AS int4)"),
            F(Int, &[Text], "ascii({0})"),
            F(Int, &[TextArray], "array_length({0}, 1)"),
            F(Int, &[Dec], "scale({0})"),
            F(Int, &[Text], "CAST(nullif({0}, '') IS NULL AS int4)"),
            F(Text, &[Text], "upper({0})"),
            F(Text, &[Text], "lower({0})"),
            F(Text, &[Text, Int], "substr({0}, {1})"),
            F(Text, &[Text, Int], "left({0}, {1})"),
            F(Text, &[Text, Text], "concat({0}, {1})"),
            F(Text, &[Text, Text], "concat_ws(',', {0}, {1})"),
            F(Text, &[Text, Text, Text], "replace({0}, {1}, {2})"),
            F(Text, &[Text], "(regexp_match({0}, 'a(.)'))[1]"),
            F(Text, &[Text], "substring({0} FROM 'b+')"),
            F(Text, &[Text], "split_part({0}, ',', 2)"),
            F(Text, &[Json], "({0} ->> 'a')"),
            F(Text, &[Json], "({0} ->> 0)"),
            F(Text, &[Json], "jsonb_typeof({0})"),
            F(Text, &[Json], "({0} #>> '{a,b}')"),
            F(Text, &[TextArray], "({0})[1]"),
            F(Text, &[TextArray], "array_to_string({0}, ',')"),
            F(Text, &[Int], "CAST({0} AS text)"),
            F(Text, &[Stamp], "to_char({0}, 'YYYY')"),
            F(Text, &[Int, Text], "format('%s-%s', {0}, {1})"),
            F(Text, &[Bytes], "encode({0}, 'hex')"),
            F(Text, &[Uuid], "CAST({0} AS text)"),
            F(Text, &[Enum], "CAST({0} AS text)"),
            F(Text, &[Text], "quote_nullable({0})"),
            F(Text, &[Text, Text], "nullif({0}, {1})"),
            F(Text, &[Json], "CAST({0} AS text)"),
            F(Bool, &[Text, Text], "starts_with({0}, {1})"),
            F(Bool, &[Text], "({0} ~ 'a')"),
            F(Bool, &[Json], "({0} ? 'a')"),
            F(Bool, &[Json, Json], "({0} @> {1})"),
            F(Bool, &[IntArray, IntArray], "({0} && {1})"),
            F(Bool, &[Date], "isfinite({0})"),
            F(Dec, &[Dec, Int], "round({0}, {1})"),
            F(Dec, &[Dec, Dec], "({0} / nullif({1}, 0))"),
            F(Dec, &[Int], "CAST({0} AS numeric)"),
            F(Dec, &[Dec], "trunc({0})"),
            F(Float, &[Float, Float], "power({0}, {1})"),
            F(Float, &[Dec], "CAST({0} AS float8)"),
            F(Float, &[Stamp], "extract(epoch FROM {0})"),
            F(Date, &[Stamp], "CAST({0} AS date)"),
            F(Date, &[Date, Int], "({0} + CAST({1} AS int4))"),
            F(Stamp, &[Stamp], "({0} + interval '1 day')"),
            F(Stamp, &[Stamp], "date_trunc('day', {0})"),
            F(Stamp, &[Date], "CAST({0} AS timestamp)"),
            F(Json, &[Text, Int], "jsonb_build_object('a', {0}, 'b', {1})"),
            F(Json, &[Int, Text], "jsonb_build_array({0}, {1})"),
            F(Json, &[Text], "to_jsonb({0})"),
            F(Json, &[Json], "({0} -> 'a')"),
            F(Json, &[Json], "({0} -> 0)"),
            F(Json, &[Json, Json], "({0} || {1})"),
            F(Json, &[Json], "jsonb_strip_nulls({0})"),
            F(Json, &[Json, Json], "jsonb_set({0}, '{a}', {1})"),
            F(Json, &[Json], "jsonb_path_query_first({0}, '$.a')"),
            F(Json, &[Text, Json], "jsonb_build_object('k', {0}, 'v', {1})"),
            F(Json, &[IntArray], "to_jsonb({0})"),
            F(Json, &[Int, Json], "CAST(json_build_object('n', {0}, 'j', {1}) AS jsonb)"),
            F(IntArray, &[Int, Int], "ARRAY[{0}, {1}]"),
            F(IntArray, &[IntArray, Int], "array_append({0}, {1})"),
            F(IntArray, &[IntArray, Int], "array_remove({0}, {1})"),
            F(IntArray, &[IntArray, IntArray], "({0} || {1})"),
            F(IntArray, &[IntArray], "({0})[1:2]"),
            F(TextArray, &[Text], "string_to_array({0}, ',')"),
            F(TextArray, &[Text, Text], "ARRAY[{0}, {1}]"),
            F(Uuid, &[Text], "CAST(md5({0}) AS uuid)"),
            F(Enum, &[Enum, Enum], "greatest({0}, {1})"),
            F(Bytes, &[Text], "convert_to({0}, 'UTF8')"),
        ],
        Dialect::Mysql => &[
            F(Int, &[Text], "LENGTH({0})"),
            F(Int, &[Text], "CHAR_LENGTH({0})"),
            F(Int, &[Int], "ABS({0})"),
            F(Int, &[Text, Text], "LOCATE({0}, {1})"),
            F(Int, &[Int, Int], "({0} DIV {1})"),
            F(Int, &[Int, Int], "({0} % {1})"),
            F(Int, &[Int, Int], "MOD({0}, {1})"),
            F(Int, &[Int, Int], "GREATEST({0}, {1})"),
            F(Int, &[Int, Int], "LEAST({0}, {1})"),
            F(Int, &[Stamp], "YEAR({0})"),
            F(Int, &[Date, Date], "DATEDIFF({0}, {1})"),
            F(Int, &[Json], "JSON_LENGTH({0})"),
            F(Int, &[Json], "JSON_DEPTH({0})"),
            F(Int, &[Text], "FIELD({0}, 'a', 'b')"),
            F(Int, &[Text], "FIND_IN_SET({0}, 'a,b')"),
            F(Int, &[Text, Text], "STRCMP({0}, {1})"),
            F(Int, &[Text], "CAST({0} AS SIGNED)"),
            F(Int, &[Bool, Int, Int], "IF({0}, {1}, {2})"),
            F(Int, &[Int, Int], "IFNULL({0}, {1})"),
            F(Int, &[Enum], "CAST({0} AS UNSIGNED)"),
            F(Text, &[Text], "UPPER({0})"),
            F(Text, &[Text, Int], "SUBSTRING({0}, {1})"),
            F(Text, &[Text, Int], "LEFT({0}, {1})"),
            F(Text, &[Text, Text], "CONCAT({0}, {1})"),
            F(Text, &[Text, Text], "CONCAT_WS(',', {0}, {1})"),
            F(Text, &[Text, Text, Text], "REPLACE({0}, {1}, {2})"),
            F(Text, &[Json], "JSON_UNQUOTE(JSON_EXTRACT({0}, '$.a'))"),
            F(Text, &[Json], "({0} ->> '$.a')"),
            F(Text, &[Json], "JSON_TYPE({0})"),
            F(Text, &[Date], "DATE_FORMAT({0}, '%Y')"),
            F(Text, &[Bytes], "HEX({0})"),
            F(Text, &[Int], "CAST({0} AS CHAR)"),
            F(Text, &[Int], "ELT({0}, 'a', 'b')"),
            F(Text, &[Text], "SUBSTRING_INDEX({0}, ',', 1)"),
            F(Text, &[Text], "REGEXP_SUBSTR({0}, 'b+')"),
            F(Text, &[Text, Text], "NULLIF({0}, {1})"),
            F(Text, &[Enum], "CONCAT({0}, '')"),
            F(Text, &[Dec], "FORMAT({0}, 1)"),
            F(Bool, &[Text], "({0} LIKE 'a%')"),
            F(Bool, &[Text], "({0} REGEXP 'a')"),
            F(Bool, &[Json], "JSON_CONTAINS({0}, '1')"),
            F(Bool, &[Text], "JSON_VALID({0})"),
            F(Bool, &[Int], "ISNULL({0})"),
            F(Dec, &[Dec, Int], "ROUND({0}, {1})"),
            F(Dec, &[Dec], "TRUNCATE({0}, 1)"),
            F(Dec, &[Dec, Dec], "({0} / {1})"),
            F(Dec, &[Int], "CAST({0} AS DECIMAL(10,2))"),
            F(Float, &[Float, Float], "({0} / {1})"),
            F(Float, &[Float], "SQRT({0})"),
            F(Float, &[Float], "LOG({0})"),
            F(Float, &[Float], "POW({0}, 2)"),
            F(Float, &[Int], "CAST({0} AS DOUBLE)"),
            F(Date, &[Stamp], "DATE({0})"),
            F(Date, &[Date], "DATE_ADD({0}, INTERVAL 1 DAY)"),
            F(Date, &[Text], "STR_TO_DATE({0}, '%Y-%m-%d')"),
            F(Date, &[Date], "LAST_DAY({0})"),
            F(Date, &[Int], "MAKEDATE(2024, {0})"),
            F(Stamp, &[Date], "TIMESTAMP({0})"),
            F(Stamp, &[Int], "FROM_UNIXTIME({0})"),
            F(Stamp, &[Stamp], "DATE_ADD({0}, INTERVAL 1 HOUR)"),
            F(Stamp, &[Stamp], "CONVERT_TZ({0}, '+00:00', '+01:00')"),
            F(Json, &[Text, Int], "JSON_OBJECT('a', {0}, 'b', {1})"),
            F(Json, &[Int, Text], "JSON_ARRAY({0}, {1})"),
            F(Json, &[Json], "JSON_EXTRACT({0}, '$.a')"),
            F(Json, &[Json], "({0} -> '$[0]')"),
            F(Json, &[Json, Int], "JSON_SET({0}, '$.a', {1})"),
            F(Json, &[Json, Json], "JSON_MERGE_PATCH({0}, {1})"),
            F(Json, &[Text], "JSON_QUOTE({0})"),
            F(Json, &[Json], "JSON_KEYS({0})"),
            F(Json, &[Text, Json], "JSON_OBJECT('k', {0}, 'v', {1})"),
            F(Bytes, &[Text], "UNHEX({0})"),
            F(Enum, &[Enum, Enum], "GREATEST({0}, {1})"),
        ],
        Dialect::Sqlite => &[
            F(Int, &[Text], "length({0})"),
            F(Int, &[Int], "abs({0})"),
            F(Int, &[Text, Text], "instr({0}, {1})"),
            F(Int, &[Text], "unicode({0})"),
            F(Int, &[Int, Int], "({0} % {1})"),
            F(Int, &[Int, Int], "({0} / {1})"),
            F(Int, &[Int, Int], "max({0}, {1})"),
            F(Int, &[Int, Int], "min({0}, {1})"),
            F(Int, &[Int], "sign({0})"),
            F(Int, &[Json], "json_array_length({0})"),
            F(Int, &[Bool, Int, Int], "iif({0}, {1}, {2})"),
            F(Int, &[Text], "CAST({0} AS INTEGER)"),
            F(Int, &[Int, Int], "ifnull({0}, {1})"),
            F(Int, &[Text], "octet_length({0})"),
            F(Int, &[Date], "unixepoch({0})"),
            F(Text, &[Text], "upper({0})"),
            F(Text, &[Text, Int], "substr({0}, {1})"),
            F(Text, &[Text], "trim({0})"),
            F(Text, &[Text, Text, Text], "replace({0}, {1}, {2})"),
            F(Text, &[Bytes], "hex({0})"),
            F(Text, &[Text], "quote({0})"),
            F(Text, &[Int], "char({0})"),
            F(Text, &[Int], "printf('%d', {0})"),
            F(Text, &[Text, Text], "({0} || {1})"),
            F(Text, &[Text, Text], "concat({0}, {1})"),
            F(Text, &[Text, Text], "concat_ws(',', {0}, {1})"),
            F(Text, &[Json], "json_extract({0}, '$.a')"),
            F(Text, &[Json], "({0} ->> '$.a')"),
            F(Text, &[Json], "json_type({0})"),
            F(Text, &[Text], "date({0})"),
            F(Text, &[Text], "datetime({0})"),
            F(Text, &[Text], "strftime('%Y', {0})"),
            F(Text, &[Int], "typeof({0})"),
            F(Text, &[Text, Text], "nullif({0}, {1})"),
            F(Bool, &[Text], "({0} LIKE 'a%')"),
            F(Bool, &[Text], "({0} GLOB 'a*')"),
            F(Bool, &[Text], "json_valid({0})"),
            F(Float, &[Float, Float], "({0} / {1})"),
            F(Float, &[Float], "sqrt({0})"),
            F(Float, &[Float], "ln({0})"),
            F(Float, &[Float, Float], "power({0}, {1})"),
            F(Float, &[Float, Int], "round({0}, {1})"),
            F(Float, &[Int], "CAST({0} AS REAL)"),
            F(Float, &[Text], "julianday({0})"),
            F(Dec, &[Int], "CAST({0} AS NUMERIC)"),
            F(Date, &[Stamp], "date({0})"),
            F(Date, &[Date], "date({0}, '+1 day')"),
            F(Stamp, &[Date], "datetime({0})"),
            F(Json, &[Text, Int], "json_object('a', {0}, 'b', {1})"),
            F(Json, &[Int, Text], "json_array({0}, {1})"),
            F(Json, &[Text], "json({0})"),
            F(Json, &[Json, Int], "json_set({0}, '$.a', {1})"),
            F(Json, &[Json, Json], "json_patch({0}, {1})"),
            F(Json, &[Json], "({0} -> '$.a')"),
            F(Json, &[Text, Json], "json_object('k', {0}, 'v', {1})"),
            F(Bytes, &[Text], "unhex({0})"),
            F(Bytes, &[Text], "CAST({0} AS BLOB)"),
        ],
        Dialect::Clickhouse => &[
            F(Int, &[Text], "length({0})"),
            F(Int, &[Int], "abs({0})"),
            F(Int, &[Text, Text], "position({0}, {1})"),
            F(Int, &[Int, Int], "greatest({0}, {1})"),
            F(Int, &[Int, Int], "least({0}, {1})"),
            F(Int, &[Date], "toYear({0})"),
            F(Int, &[Date, Date], "dateDiff('day', {0}, {1})"),
            F(Int, &[Text], "toInt32OrNull({0})"),
            F(Int, &[Text], "toInt64OrZero({0})"),
            F(Int, &[IntArray], "length({0})"),
            F(Int, &[IntArray, Int], "indexOf({0}, {1})"),
            F(Int, &[IntArray], "arrayElement({0}, 1)"),
            F(Int, &[Int, Int], "nullIf({0}, {1})"),
            F(Int, &[Int, Int], "ifNull({0}, {1})"),
            F(Int, &[Bool, Int, Int], "if({0}, {1}, {2})"),
            F(Int, &[IntArray], "arraySum({0})"),
            F(Int, &[IntArray], "arrayJoin({0})"),
            F(Text, &[Text], "upper({0})"),
            F(Text, &[Text, Int], "substring({0}, {1})"),
            F(Text, &[Text, Text], "concat({0}, {1})"),
            F(Text, &[Text, Text, Text], "replaceAll({0}, {1}, {2})"),
            F(Text, &[Int], "toString({0})"),
            F(Text, &[Text], "JSONExtractString({0}, 'a')"),
            F(Text, &[TextArray], "arrayElement({0}, 1)"),
            F(Text, &[Text, Text], "nullIf({0}, {1})"),
            F(Text, &[Enum], "toString({0})"),
            F(Text, &[Text], "trimBoth({0})"),
            F(Bool, &[Text], "({0} LIKE 'a%')"),
            F(Bool, &[IntArray, Int], "has({0}, {1})"),
            F(Bool, &[Int], "isNull({0})"),
            F(Dec, &[Dec], "round({0}, 1)"),
            F(Dec, &[Int], "toDecimal64({0}, 2)"),
            F(Float, &[Float, Float], "({0} / {1})"),
            F(Float, &[Float], "sqrt({0})"),
            F(Float, &[Int], "toFloat64({0})"),
            F(Date, &[Stamp], "toDate({0})"),
            F(Date, &[Text], "toDateOrNull({0})"),
            F(Stamp, &[Date], "toDateTime({0})"),
            F(Stamp, &[Stamp], "addDays({0}, 1)"),
            F(IntArray, &[Int, Int], "[{0}, {1}]"),
            F(IntArray, &[IntArray, Int], "arrayPushBack({0}, {1})"),
            F(TextArray, &[Text], "splitByChar(',', {0})"),
            F(Uuid, &[Text], "toUUIDOrNull({0})"),
        ],
    }
}

/// An aggregate: what it gives, the sort it reads (None for `count(*)`), and its text.
struct A(Sort, Option<Sort>, &'static str);

fn aggregates(dialect: Dialect) -> &'static [A] {
    match dialect {
        Dialect::Postgres => &[
            A(Int, None, "count(*)"),
            A(Int, Some(Text), "count({0})"),
            A(Int, Some(Int), "count(DISTINCT {0})"),
            A(Int, Some(Int), "max({0})"),
            A(Int, Some(Int), "min({0})"),
            A(Dec, Some(Int), "sum({0})"),
            A(Dec, Some(Int), "avg({0})"),
            A(Dec, Some(Dec), "sum({0})"),
            A(Float, Some(Float), "sum({0})"),
            A(Text, Some(Text), "string_agg({0}, ',')"),
            A(Text, Some(Text), "string_agg({0}, ',' ORDER BY {0})"),
            A(Text, Some(Text), "max({0})"),
            A(Bool, Some(Bool), "bool_and({0})"),
            A(Bool, Some(Bool), "every({0})"),
            A(Date, Some(Date), "min({0})"),
            A(Stamp, Some(Stamp), "max({0})"),
            A(Json, Some(Int), "jsonb_agg({0})"),
            A(Json, Some(Text), "CAST(json_agg({0}) AS jsonb)"),
            A(Json, Some(Text), "jsonb_object_agg(coalesce({0}, ''), 1)"),
            A(Json, Some(Json), "jsonb_agg({0} ORDER BY {0})"),
            A(Json, Some(Int), "coalesce(jsonb_agg({0}), '[]')"),
            A(IntArray, Some(Int), "array_agg({0})"),
            A(IntArray, Some(Int), "array_agg(DISTINCT {0})"),
            A(TextArray, Some(Text), "array_agg({0} ORDER BY {0})"),
            A(Int, Some(Bool), "count(*) FILTER (WHERE {0})"),
            A(Int, Some(Int), "max({0}) FILTER (WHERE {0} > 0)"),
            A(Enum, Some(Enum), "max({0})"),
        ],
        Dialect::Mysql => &[
            A(Int, None, "COUNT(*)"),
            A(Int, Some(Text), "COUNT({0})"),
            A(Int, Some(Int), "COUNT(DISTINCT {0})"),
            A(Int, Some(Int), "MAX({0})"),
            A(Int, Some(Int), "MIN({0})"),
            A(Dec, Some(Int), "SUM({0})"),
            A(Dec, Some(Int), "AVG({0})"),
            A(Dec, Some(Dec), "SUM({0})"),
            A(Float, Some(Float), "SUM({0})"),
            A(Text, Some(Text), "GROUP_CONCAT({0})"),
            A(Text, Some(Text), "GROUP_CONCAT({0} ORDER BY {0} SEPARATOR ';')"),
            A(Text, Some(Text), "MAX({0})"),
            A(Int, Some(Int), "BIT_OR({0})"),
            A(Date, Some(Date), "MIN({0})"),
            A(Stamp, Some(Stamp), "MAX({0})"),
            A(Json, Some(Int), "JSON_ARRAYAGG({0})"),
            A(Json, Some(Text), "JSON_OBJECTAGG(COALESCE({0}, ''), 1)"),
            A(Float, Some(Int), "STDDEV({0})"),
            A(Enum, Some(Enum), "MAX({0})"),
        ],
        Dialect::Sqlite => &[
            A(Int, None, "count(*)"),
            A(Int, Some(Text), "count({0})"),
            A(Int, Some(Int), "count(DISTINCT {0})"),
            A(Int, Some(Int), "max({0})"),
            A(Int, Some(Int), "min({0})"),
            A(Int, Some(Int), "sum({0})"),
            A(Float, Some(Int), "total({0})"),
            A(Float, Some(Int), "avg({0})"),
            A(Float, Some(Float), "sum({0})"),
            A(Text, Some(Text), "group_concat({0})"),
            A(Text, Some(Text), "string_agg({0}, ';')"),
            A(Text, Some(Text), "max({0})"),
            A(Json, Some(Int), "json_group_array({0})"),
            A(Json, Some(Text), "json_group_object(coalesce({0}, ''), 1)"),
            A(Int, Some(Bool), "count(*) FILTER (WHERE {0})"),
            A(Float, Some(Float), "median({0})"),
        ],
        Dialect::Clickhouse => &[
            A(Int, None, "count()"),
            A(Int, Some(Text), "count({0})"),
            A(Int, Some(Int), "uniq({0})"),
            A(Int, Some(Int), "max({0})"),
            A(Int, Some(Int), "min({0})"),
            A(Int, Some(Int), "sum({0})"),
            A(Int, Some(Int), "any({0})"),
            A(Int, Some(Int), "anyLast({0})"),
            A(Float, Some(Int), "avg({0})"),
            A(Text, Some(Text), "max({0})"),
            A(Text, Some(Text), "argMax({0}, {0})"),
            A(IntArray, Some(Int), "groupArray({0})"),
            A(TextArray, Some(Text), "groupUniqArray({0})"),
            A(Int, Some(Bool), "countIf({0})"),
            A(Int, Some(Int), "sumIf({0}, {0} > 0)"),
            A(Int, Some(Int), "maxOrNull({0})"),
            A(Date, Some(Date), "min({0})"),
        ],
    }
}

/// A window function: what it gives, the sort it reads, and its text before `OVER`.
struct W(Sort, Option<Sort>, &'static str);

fn windows(dialect: Dialect) -> &'static [W] {
    match dialect {
        Dialect::Postgres | Dialect::Sqlite => &[
            W(Int, None, "row_number()"),
            W(Int, None, "rank()"),
            W(Int, None, "dense_rank()"),
            W(Int, None, "ntile(2)"),
            W(Int, Some(Int), "lag({0})"),
            W(Int, Some(Int), "lead({0}, 1, 0)"),
            W(Text, Some(Text), "first_value({0})"),
            W(Text, Some(Text), "last_value({0})"),
            W(Text, Some(Text), "nth_value({0}, 2)"),
            W(Int, Some(Int), "sum({0})"),
            W(Int, None, "count(*)"),
            W(Int, Some(Int), "max({0})"),
        ],
        Dialect::Mysql => &[
            W(Int, None, "ROW_NUMBER()"),
            W(Int, None, "RANK()"),
            W(Int, None, "NTILE(2)"),
            W(Int, Some(Int), "LAG({0})"),
            W(Int, Some(Int), "LEAD({0}, 1, 0)"),
            W(Text, Some(Text), "FIRST_VALUE({0})"),
            W(Text, Some(Text), "NTH_VALUE({0}, 2)"),
            W(Int, Some(Int), "SUM({0})"),
            W(Int, None, "COUNT(*)"),
        ],
        Dialect::Clickhouse => &[
            W(Int, None, "row_number()"),
            W(Int, None, "rank()"),
            W(Int, Some(Int), "lagInFrame({0})"),
            W(Int, Some(Int), "sum({0})"),
            W(Int, None, "count()"),
            W(Text, Some(Text), "first_value({0})"),
        ],
    }
}

/// A column as a relation's alias names it, or bare where the relation has none.
fn qualified(alias: &str, column: &str) -> String {
    if alias.is_empty() { column.to_string() } else { format!("{alias}.{column}") }
}

/// Fills `{0}`, `{1}`… of a template.
fn fill(template: &str, args: &[String]) -> String {
    let mut out = template.to_string();
    for (i, a) in args.iter().enumerate() {
        out = out.replace(&format!("{{{i}}}"), a);
    }
    out
}

pub struct Gen<'d> {
    pub d: &'d mut Draw,
    pub dialect: Dialect,
    params: usize,
    aliases: usize,
    /// Drawing a schema's view, which may hold no parameter.
    no_params: bool,
    /// Drawing a value a write gives a column, which no parameter is cast to `nullable(…)` in: the
    /// author's own word that it may be NULL, which a NOT NULL column refuses.
    written: bool,
    f: Features,
}

impl<'d> Gen<'d> {
    pub fn new(d: &'d mut Draw, dialect: Dialect) -> Gen<'d> {
        Gen { d, dialect, params: 0, aliases: 0, no_params: false, written: false, f: Features::ALL }
    }

    fn alias(&mut self) -> String {
        self.aliases += 1;
        format!("a{}", self.aliases)
    }

    // -----------------------------------------------------------------------------------------
    // Values
    // -----------------------------------------------------------------------------------------

    /// A literal of the sort, which may be a NULL of it.
    fn literal(&mut self, sort: Sort) -> String {
        let d = self.dialect;
        let pick = |g: &mut Gen, items: &[&str]| g.d.pick(items).to_string();
        match (sort, d) {
            (Int, _) => pick(self, &["1", "0", "-1", "7", "2147483647", "100"]),
            (Dec, Dialect::Clickhouse) => pick(self, &["toDecimal64('1.5', 4)", "toDecimal64('0', 4)", "toDecimal64('-2.25', 4)"]),
            (Dec, _) => pick(self, &["1.50", "0.00", "-2.25", "99999.99"]),
            (Float, Dialect::Postgres) => pick(self, &["1.5::float8", "0::float8", "-2.5::float8", "'NaN'::float8"]),
            (Float, Dialect::Mysql) => pick(self, &["1.5e0", "0e0", "-2.5e0"]),
            (Float, _) => pick(self, &["1.5", "0.0", "-2.5"]),
            (Text, Dialect::Clickhouse) => pick(self, &["'a'", "''", "'b,c'", "'abc'", "'{\"a\":1}'", "'12'"]),
            (Text, _) => pick(self, &["'a'", "''", "'b,c'", "'abc'", "'{\"a\":1}'", "'2024-01-02'"]),
            (Bool, Dialect::Sqlite) => pick(self, &["1", "0"]),
            (Bool, _) => pick(self, &["true", "false"]),
            (Date, Dialect::Postgres | Dialect::Mysql) => pick(self, &["DATE '2024-01-02'", "DATE '1970-01-01'", "DATE '2000-02-29'"]),
            (Date, Dialect::Sqlite) => pick(self, &["'2024-01-02'", "'1970-01-01'", "'x'"]),
            (Date, Dialect::Clickhouse) => pick(self, &["toDate('2024-01-02')", "toDate('1970-01-01')"]),
            (Stamp, Dialect::Postgres) => pick(self, &["TIMESTAMPTZ '2024-01-02 03:04:05+00'", "TIMESTAMPTZ '1970-01-01 00:00:00+00'", "'infinity'::timestamptz"]),
            (Stamp, Dialect::Mysql) => pick(self, &["TIMESTAMP '2024-01-02 03:04:05'", "TIMESTAMP '1970-01-02 00:00:00'"]),
            (Stamp, Dialect::Sqlite) => pick(self, &["'2024-01-02 03:04:05'", "'1970-01-01 00:00:00'"]),
            (Stamp, Dialect::Clickhouse) => pick(self, &["toDateTime('2024-01-02 03:04:05')", "toDateTime('1970-01-02 00:00:00')"]),
            (Json, Dialect::Postgres) => pick(self, &["'{\"a\": 1}'::jsonb", "'[1, 2]'::jsonb", "'null'::jsonb", "'{}'::jsonb", "'{\"a\": {\"b\": \"x\"}}'::jsonb"]),
            (Json, Dialect::Mysql) => pick(self, &["CAST('{\"a\": 1}' AS JSON)", "CAST('[1, 2]' AS JSON)", "CAST('null' AS JSON)", "JSON_OBJECT()"]),
            (Json, _) => pick(self, &["'{\"a\": 1}'", "'[1, 2]'", "'null'", "'{}'"]),
            (Bytes, Dialect::Postgres) => pick(self, &["'\\x0102'::bytea", "''::bytea"]),
            (Bytes, _) => pick(self, &["X'0102'", "X''"]),
            (IntArray, Dialect::Postgres) => pick(self, &["ARRAY[1, 2]", "'{}'::int4[]", "ARRAY[NULL, 1]::int4[]"]),
            (IntArray, _) => pick(self, &["[1, 2]", "CAST([] AS Array(Int32))"]),
            (TextArray, Dialect::Postgres) => pick(self, &["ARRAY['a', 'b']", "'{}'::text[]"]),
            (TextArray, _) => pick(self, &["['a', 'b']", "CAST([] AS Array(String))"]),
            (Enum, Dialect::Postgres) => pick(self, &["'a'::mood", "'c'::mood"]),
            (Enum, _) => pick(self, &["'a'", "'c'"]),
            (Uuid, Dialect::Postgres) => "'00000000-0000-0000-0000-000000000001'::uuid".into(),
            (Uuid, _) => "toUUID('00000000-0000-0000-0000-000000000001')".into(),
        }
    }

    /// The type a cast to the sort names.
    fn cast_type(&self, sort: Sort) -> &'static str {
        match (self.dialect, sort) {
            (Dialect::Postgres, Int) => "int4",
            (Dialect::Postgres, Dec) => "numeric",
            (Dialect::Postgres, Float) => "float8",
            (Dialect::Postgres, Text) => "text",
            (Dialect::Postgres, Bool) => "bool",
            (Dialect::Postgres, Date) => "date",
            (Dialect::Postgres, Stamp) => "timestamptz",
            (Dialect::Postgres, Json) => "jsonb",
            (Dialect::Postgres, Bytes) => "bytea",
            (Dialect::Postgres, IntArray) => "int4[]",
            (Dialect::Postgres, TextArray) => "text[]",
            (Dialect::Postgres, Enum) => "mood",
            (Dialect::Postgres, Uuid) => "uuid",
            (Dialect::Mysql, Int | Bool) => "SIGNED",
            (Dialect::Mysql, Dec) => "DECIMAL(10,2)",
            (Dialect::Mysql, Float) => "DOUBLE",
            (Dialect::Mysql, Date) => "DATE",
            (Dialect::Mysql, Stamp) => "DATETIME",
            (Dialect::Mysql, Json) => "JSON",
            (Dialect::Mysql, Bytes) => "BINARY",
            (Dialect::Mysql, _) => "CHAR",
            (Dialect::Sqlite, Int | Bool) => "INTEGER",
            (Dialect::Sqlite, Float) => "REAL",
            (Dialect::Sqlite, Dec) => "NUMERIC",
            (Dialect::Sqlite, Bytes) => "BLOB",
            (Dialect::Sqlite, _) => "TEXT",
            (Dialect::Clickhouse, Int) => "Int64",
            (Dialect::Clickhouse, Dec) => "Decimal(18, 4)",
            (Dialect::Clickhouse, Float) => "Float64",
            (Dialect::Clickhouse, Bool) => "Bool",
            (Dialect::Clickhouse, Date) => "Date",
            (Dialect::Clickhouse, Stamp) => "DateTime",
            (Dialect::Clickhouse, IntArray) => "Array(Int32)",
            (Dialect::Clickhouse, TextArray) => "Array(String)",
            (Dialect::Clickhouse, Uuid) => "UUID",
            (Dialect::Clickhouse, _) => "String",
        }
    }

    /// A NULL of the sort.
    fn null(&self, sort: Sort) -> String {
        match self.dialect {
            Dialect::Clickhouse if matches!(sort, IntArray | TextArray) => format!("CAST([] AS {})", self.cast_type(sort)),
            Dialect::Postgres => format!("CAST(NULL AS {})", self.cast_type(sort)),
            Dialect::Clickhouse => format!("CAST(NULL AS Nullable({}))", self.cast_type(sort)),
            _ => "NULL".into(),
        }
    }

    /// One of `sorts` the dialect has.
    fn sort_of(&mut self, sorts: &[Sort]) -> Sort {
        let dialect = self.dialect;
        let had: Vec<Sort> = sorts.iter().copied().filter(|s| s.in_dialect(dialect)).collect();
        *self.d.pick(&had)
    }

    /// A parameter of the sort, each with a name of its own.
    fn param(&mut self, sort: Sort) -> String {
        if self.no_params {
            return self.literal(sort);
        }
        self.params += 1;
        let n = self.params;
        match self.dialect {
            Dialect::Clickhouse => {
                let nullable = self.d.chance(30);
                let ty = self.cast_type(sort);
                if nullable { format!("{{p{n}:Nullable({ty})}}") } else { format!("{{p{n}:{ty}}}") }
            }
            Dialect::Postgres => match self.d.weighted(&[2, 4, if self.written { 0 } else { 1 }]) {
                0 => format!(":p{n}"),
                1 => format!(":p{n}::{}", self.cast_type(sort)),
                _ => format!(":p{n}::nullable({})", self.cast_type(sort)),
            },
            _ => match self.d.weighted(&[3, 1]) {
                0 => format!(":p{n}"),
                _ => format!("CAST(:p{n} AS {})", self.cast_type(sort)),
            },
        }
    }

    // -----------------------------------------------------------------------------------------
    // Expressions
    // -----------------------------------------------------------------------------------------

    /// The columns in reach of the sort: the group keys in a grouped query, else every column in scope.
    fn columns(cx: &Cx, sort: Sort) -> Vec<String> {
        match cx.grouped {
            Some(keys) => keys.iter().filter(|(_, s)| *s == sort).map(|(e, _)| e.clone()).collect(),
            None => cx.scope.iter().flat_map(|r| r.columns.iter().filter(|(_, s)| *s == sort).map(move |(c, _)| if r.alias.is_empty() { c.clone() } else { format!("{}.{c}", r.alias) })).collect(),
        }
    }

    /// An expression that gives the sort.
    fn expr(&mut self, want: Sort, cx: &Cx, depth: u32) -> String {
        let columns = Self::columns(cx, want);
        let deep = depth >= 3 || self.d.exhausted();
        let aggregate = cx.grouped.is_some();
        // The kinds of expression, each with its weight here; the first is the simplest.
        let f = self.f;
        let on = |yes: bool, weight: u64| if yes { weight } else { 0 };
        let mut kinds: Vec<(u8, u64)> = vec![(0, if columns.is_empty() { 0 } else { 40 }), (1, 14), (2, on(f.null, 3))];
        if !cx.plain {
            kinds.push((3, on(f.param, 6)));
        }
        if !deep {
            kinds.extend([(4, on(f.case, 5)), (5, on(f.null, 5)), (6, on(f.function, 12)), (7, if want.numeric() { 6 } else { 0 })]);
            if !cx.plain {
                let castable = matches!(want, Int | Dec | Float | Text | Bool | Date | Stamp);
                let rows = self.dialect == Dialect::Postgres && want == Json && cx.grouped.is_none() && !cx.scope.is_empty();
                kinds.extend([(8, on(f.subquery && depth < 2, 4)), (9, if aggregate { 20 } else { 0 }), (10, on(f.window && cx.window && depth == 0, 6)), (11, if castable { 3 } else { 0 }), (14, on(rows && f.json, 6))]);
            }
            if want == Bool {
                kinds.push((12, 40));
            }
            if want == Text {
                kinds.push((13, 5));
            }
        }
        let weights: Vec<u64> = kinds.iter().map(|k| k.1).collect();
        let kind = kinds[self.d.weighted(&weights)].0;
        match kind {
            0 => self.d.pick(&columns).clone(),
            1 => self.literal(want),
            2 => self.null(want),
            3 => self.param(want),
            4 => self.case(want, cx, depth),
            5 => {
                let n = self.d.count(2, 3);
                let args: Vec<String> = (0..n).map(|_| self.expr(want, cx, depth + 1)).collect();
                match self.dialect {
                    Dialect::Mysql if n == 2 && self.d.chance(30) => format!("IFNULL({})", args.join(", ")),
                    Dialect::Clickhouse if n == 2 && self.d.chance(30) => format!("ifNull({})", args.join(", ")),
                    _ => format!("COALESCE({})", args.join(", ")),
                }
            }
            6 => self.function(want, cx, depth),
            7 => {
                let op = *self.d.pick(&["+", "-", "*", "/"]);
                let (a, b) = (self.expr(want, cx, depth + 1), self.expr(want, cx, depth + 1));
                format!("({a} {op} {b})")
            }
            8 => self.scalar_subquery(want, cx, depth),
            9 => self.aggregate(want, cx, depth),
            10 => self.window(want, cx),
            11 => {
                let from = *self.d.pick(match want {
                    Int | Dec | Float => &[Int, Text, Dec, Float],
                    Bool => &[Text, Int, Bool],
                    Date | Stamp => &[Text, Date, Stamp],
                    _ => &[Int, Text, Dec, Float, Date, Stamp, Bool],
                });
                let inner = self.expr(from, cx, depth + 1);
                format!("CAST({inner} AS {})", self.cast_type(want))
            }
            12 => self.condition(cx, depth),
            14 => {
                // A whole row as JSON: every field of a relation, which an outer join may make NULL.
                let a = self.d.pick(cx.scope).alias.clone();
                self.d.pick(&[format!("to_jsonb({a})"), format!("CAST(row_to_json({a}) AS jsonb)"), format!("jsonb_build_object('row', to_jsonb({a}))")]).clone()
            }
            _ => {
                let (a, b) = (self.expr(Text, cx, depth + 1), self.expr(Text, cx, depth + 1));
                match self.dialect {
                    Dialect::Mysql => format!("CONCAT({a}, {b})"),
                    Dialect::Clickhouse => format!("concat({a}, {b})"),
                    _ => format!("({a} || {b})"),
                }
            }
        }
    }

    fn case(&mut self, want: Sort, cx: &Cx, depth: u32) -> String {
        let n = self.d.count(1, 2);
        let mut out = String::from("CASE");
        for _ in 0..n {
            let when = self.condition(cx, depth + 1);
            let then = self.expr(want, cx, depth + 1);
            out.push_str(&format!(" WHEN {when} THEN {then}"));
        }
        if self.d.chance(60) {
            out.push_str(&format!(" ELSE {}", self.expr(want, cx, depth + 1)));
        }
        out.push_str(" END");
        out
    }

    fn function(&mut self, want: Sort, cx: &Cx, depth: u32) -> String {
        let menu: Vec<&F> = functions(self.dialect).iter().filter(|f| f.0 == want).collect();
        if menu.is_empty() {
            return self.literal(want);
        }
        let f = *self.d.pick(&menu);
        let args: Vec<String> = f.1.iter().map(|&s| self.expr(s, cx, depth + 1)).collect();
        fill(f.2, &args)
    }

    /// A condition: a comparison, a test for NULL, AND, OR, NOT, EXISTS, IN, LIKE or BETWEEN.
    fn condition(&mut self, cx: &Cx, depth: u32) -> String {
        if depth >= 4 || self.d.exhausted() {
            let s = *self.d.pick(&[Int, Text]);
            let a = self.expr(s, cx, 4);
            return format!("{a} IS NOT NULL");
        }
        let comparable = [Int, Text, Dec, Date, Stamp, Float, Enum, Bool];
        let sub = !cx.plain && depth < 2 && self.f.subquery;
        match self.d.weighted(&[30, 14, 8, 6, 3, if sub { 5 } else { 0 }, 5, if sub { 3 } else { 0 }, 3, 2, 3, 6]) {
            0 => {
                let s = *self.d.pick(&comparable);
                let op = *self.d.pick(&["=", "<", ">", "<>", "<=", ">="]);
                let a = self.expr(s, cx, depth + 1);
                let b = self.expr(s, cx, depth + 1);
                format!("{a} {op} {b}")
            }
            1 => {
                let s = self.sort_of(&[Int, Text, Json, Dec, Date, Bool, Stamp]);
                let a = self.expr(s, cx, depth + 1);
                if self.d.chance(50) { format!("{a} IS NULL") } else { format!("{a} IS NOT NULL") }
            }
            2 => format!("({} AND {})", self.condition(cx, depth + 1), self.condition(cx, depth + 1)),
            3 => format!("({} OR {})", self.condition(cx, depth + 1), self.condition(cx, depth + 1)),
            4 => format!("NOT ({})", self.condition(cx, depth + 1)),
            5 => {
                let q = self.subquery(None, cx, depth + 1);
                if self.d.chance(30) { format!("NOT EXISTS ({q})") } else { format!("EXISTS ({q})") }
            }
            6 => {
                let s = *self.d.pick(&[Int, Text]);
                let a = self.expr(s, cx, depth + 1);
                let n = self.d.count(1, 3);
                let list: Vec<String> = (0..n).map(|_| self.expr(s, cx, depth + 1)).collect();
                format!("{a} {}IN ({})", if self.d.chance(25) { "NOT " } else { "" }, list.join(", "))
            }
            7 => {
                let s = *self.d.pick(&[Int, Text]);
                let a = self.expr(s, cx, depth + 1);
                let q = self.subquery(Some(&[s]), cx, depth + 1);
                format!("{a} {}IN ({q})", if self.d.chance(30) { "NOT " } else { "" })
            }
            8 => {
                let a = self.expr(Text, cx, depth + 1);
                format!("{a} LIKE '%a%'")
            }
            9 => {
                let a = self.expr(Int, cx, depth + 1);
                let (lo, hi) = (self.expr(Int, cx, depth + 1), self.expr(Int, cx, depth + 1));
                format!("{a} BETWEEN {lo} AND {hi}")
            }
            10 => {
                let s = *self.d.pick(&[Int, Text]);
                let a = self.expr(s, cx, depth + 1);
                let b = self.expr(s, cx, depth + 1);
                match self.dialect {
                    Dialect::Mysql => format!("NOT ({a} <=> {b})"),
                    Dialect::Sqlite => format!("{a} IS NOT {b}"),
                    Dialect::Clickhouse => format!("NOT isNotDistinctFrom({a}, {b})"),
                    Dialect::Postgres => format!("{a} IS DISTINCT FROM {b}"),
                }
            }
            _ => {
                let columns = Self::columns(cx, Bool);
                if columns.is_empty() { self.literal(Bool) } else { self.d.pick(&columns).clone() }
            }
        }
    }

    fn aggregate(&mut self, want: Sort, cx: &Cx, depth: u32) -> String {
        let menu: Vec<&A> = aggregates(self.dialect).iter().filter(|a| a.0 == want).collect();
        if menu.is_empty() {
            return self.literal(want);
        }
        if self.dialect == Dialect::Postgres && want == Json && !cx.scope.is_empty() && self.d.chance(25) {
            let r = self.d.pick(cx.scope).alias.clone();
            return self.d.pick(&[format!("jsonb_agg({r})"), format!("CAST(json_agg({r}) AS jsonb)"), format!("coalesce(jsonb_agg({r}), '[]')")]).clone();
        }
        let a = *self.d.pick(&menu);
        let Some(arg) = a.1 else { return a.2.to_string() };
        // The argument reads the rows of the group: any column in scope, but no other aggregate.
        let inner = Cx { grouped: None, window: false, ..*cx };
        let e = self.expr(arg, &inner, depth + 1);
        fill(a.2, &[e])
    }

    fn window(&mut self, want: Sort, cx: &Cx) -> String {
        let menu: Vec<&W> = windows(self.dialect).iter().filter(|w| w.0 == want).collect();
        if menu.is_empty() {
            return self.literal(want);
        }
        let w = *self.d.pick(&menu);
        let inner = Cx { window: false, ..*cx };
        let arg = w.1.map(|s| self.expr(s, &inner, 2));
        let call = fill(w.2, &arg.into_iter().collect::<Vec<_>>());
        let mut spec = Vec::new();
        if self.d.chance(50) {
            let s = *self.d.pick(&[Int, Text]);
            spec.push(format!("PARTITION BY {}", self.expr(s, &inner, 3)));
        }
        if self.d.chance(70) {
            let s = *self.d.pick(&[Int, Text, Date]);
            spec.push(format!("ORDER BY {}", self.expr(s, &inner, 3)));
            if self.d.chance(20) && self.dialect != Dialect::Clickhouse {
                spec.push(self.d.pick(&["ROWS BETWEEN 1 PRECEDING AND CURRENT ROW", "ROWS BETWEEN CURRENT ROW AND UNBOUNDED FOLLOWING", "RANGE BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW"]).to_string());
            }
        }
        format!("{call} OVER ({})", spec.join(" "))
    }

    fn scalar_subquery(&mut self, want: Sort, cx: &Cx, depth: u32) -> String {
        format!("({})", self.subquery(Some(&[want]), cx, depth + 1))
    }

    /// A query inside an expression, which may read the columns of the query around it. One that
    /// gives a scalar returns one row at most: an aggregate without GROUP BY, or LIMIT 1.
    fn subquery(&mut self, want: Option<&[Sort]>, cx: &Cx, depth: u32) -> String {
        let outer: Vec<Rel> = if cx.grouped.is_some() { Vec::new() } else { cx.scope.to_vec() };
        let q = self.select(want, &outer, cx.sources, depth.max(1), want.map(|w| w.len() == 1).unwrap_or(false) && want != Some(&[Bool]));
        q.sql
    }

    // -----------------------------------------------------------------------------------------
    // Queries
    // -----------------------------------------------------------------------------------------

    /// A SELECT, perhaps with a set operation, giving `want`'s sorts where it is given. Where
    /// `scalar`, it returns one row at most.
    fn select(&mut self, want: Option<&[Sort]>, outer: &[Rel], sources: &[Source], depth: u32, scalar: bool) -> Query {
        let left = self.simple_select(want, outer, sources, depth, scalar);
        if scalar || depth >= 2 || !self.f.setop || !self.d.chance(if depth == 0 { 12 } else { 5 }) {
            return left;
        }
        let sorts: Vec<Sort> = left.columns.iter().map(|c| c.1).collect();
        let right = self.simple_select(Some(&sorts), outer, sources, depth + 1, false);
        let op = match self.dialect {
            Dialect::Clickhouse => *self.d.pick(&["UNION ALL", "UNION DISTINCT", "INTERSECT", "EXCEPT"]),
            Dialect::Mysql => *self.d.pick(&["UNION ALL", "UNION", "INTERSECT", "EXCEPT"]),
            _ => *self.d.pick(&["UNION ALL", "UNION", "INTERSECT", "EXCEPT", "INTERSECT ALL", "EXCEPT ALL"]),
        };
        let op = if self.dialect == Dialect::Sqlite && op.ends_with(" ALL") && op != "UNION ALL" { "UNION ALL" } else { op };
        // SQLite takes no parentheses around a compound's arms, so neither arm orders or limits.
        let wrap = |q: &Query| if q.plain { q.sql.clone() } else { format!("SELECT * FROM ({}) AS s", q.sql) };
        let (l, r) = if self.dialect == Dialect::Sqlite { (wrap(&left), wrap(&right)) } else { (format!("({})", left.sql), format!("({})", right.sql)) };
        let mut sql = format!("{l} {op} {r}");
        if self.d.chance(30) {
            sql.push_str(&format!(" ORDER BY 1{}", if self.d.chance(30) { " DESC" } else { "" }));
            if self.d.chance(30) {
                sql.push_str(" LIMIT 1");
            }
        }
        Query { sql, columns: left.columns, plain: false }
    }

    fn simple_select(&mut self, want: Option<&[Sort]>, outer: &[Rel], sources: &[Source], depth: u32, scalar: bool) -> Query {
        let f = self.f;
        let mut sources = sources.to_vec();
        let mut with = Vec::new();
        let mut recursive = false;
        if depth == 0 && f.with && self.d.chance(if self.dialect == Dialect::Clickhouse { 5 } else { 18 }) {
            let n = self.d.count(1, 2);
            for i in 0..n {
                let name = format!("w{i}");
                if self.dialect != Dialect::Clickhouse && self.d.chance(25) {
                    let (text, columns) = self.recursive(&name, &sources);
                    with.push(text);
                    recursive = true;
                    sources.push(Source { name, columns });
                } else {
                    let q = self.select(None, &[], &sources, 1, false);
                    with.push(format!("{name} AS ({})", q.sql));
                    sources.push(Source { name, columns: q.columns });
                }
            }
        }
        // FROM
        let mut scope: Vec<Rel> = Vec::new();
        let mut from = String::new();
        let items = if sources.is_empty() { 0 } else { 1 + self.d.weighted(&[50, 35, 15]) };
        for i in 0..items {
            let (text, rel, lateral) = self.from_item(&sources, &scope, outer, depth);
            if i == 0 {
                from = text;
            } else {
                let mut kinds: Vec<&str> = vec!["JOIN", "CROSS JOIN"];
                if f.outer {
                    kinds.extend(["LEFT JOIN", "RIGHT JOIN"]);
                    if self.dialect != Dialect::Mysql {
                        kinds.push("FULL JOIN");
                    }
                }
                // An item that reads the items before it takes no RIGHT or FULL join.
                if lateral {
                    kinds.retain(|k| matches!(*k, "JOIN" | "CROSS JOIN" | "LEFT JOIN"));
                }
                let kind = *self.d.pick(&kinds);
                if kind == "CROSS JOIN" {
                    from.push_str(&format!(" CROSS JOIN {text}"));
                } else if lateral {
                    from.push_str(&format!(" {kind} {text} ON {}", self.truth()));
                } else {
                    let on = self.join_condition(&scope, &rel, &sources, true);
                    from.push_str(&format!(" {kind} {text} {on}"));
                }
            }
            scope.push(rel);
        }
        let mut all: Vec<Rel> = outer.to_vec();
        all.extend(scope.iter().cloned());
        let base = Cx { scope: &all, grouped: None, window: false, plain: false, sources: &sources };
        // WHERE
        let filter = if !scope.is_empty() && self.d.chance(45) { Some(self.where_clause(&base, &scope, depth)) } else { None };
        // GROUP BY: none, or keys; a scalar subquery with no LIMIT is an aggregate with no keys.
        let grouped_query = f.aggregate && (scalar && self.d.chance(60) || self.d.chance(if depth == 0 { 22 } else { 12 }));
        let mut keys: Vec<(String, Sort)> = Vec::new();
        if grouped_query && !(scalar && depth > 0) {
            let n = if scope.is_empty() { 0 } else { self.d.count(0, 2) };
            for _ in 0..n {
                let s = *self.d.pick(&[Int, Text, Date, Bool, Enum]);
                let cs = Self::columns(&Cx { scope: &scope, ..base }, s);
                if let Some(c) = (!cs.is_empty()).then(|| self.d.pick(&cs).clone()) {
                    if !keys.iter().any(|(k, _)| *k == c) {
                        keys.push((c, s));
                    }
                }
            }
        }
        let grouped = grouped_query.then_some(keys.as_slice());
        let cx = Cx { grouped, window: depth == 0 && !scalar, ..base };
        // The select list.
        let star = want.is_none() && grouped.is_none() && !scope.is_empty() && self.d.chance(6);
        let mut columns: Vec<(String, Sort)> = Vec::new();
        let mut items: Vec<String> = Vec::new();
        let mut first = String::new();
        if star {
            items.push("*".into());
            for r in &scope {
                columns.extend(r.columns.iter().cloned());
            }
        } else {
            let sorts: Vec<Sort> = match want {
                Some(w) => w.to_vec(),
                None => {
                    let n = self.d.count(1, 4);
                    let menu: &[Sort] = if self.f.json { &[Int, Text, Json, Bool, Dec, Date, Stamp, Float, IntArray, Enum] } else { &[Int, Text, Bool, Dec, Date, Stamp, Float, IntArray, Enum] };
                    (0..n).map(|_| self.sort_of(menu)).collect()
                }
            };
            for (i, s) in sorts.iter().enumerate() {
                let e = self.expr(*s, &cx, 0);
                if i == 0 {
                    first = e.clone();
                }
                let name = format!("c{i}");
                items.push(format!("{e} AS {name}"));
                columns.push((name, *s));
            }
        }
        // DISTINCT, or on Postgres DISTINCT ON the first column, whose ORDER BY starts with it.
        let distinct_on = self.dialect == Dialect::Postgres && !scalar && !star && grouped.is_none() && self.d.chance(5);
        let distinct = !distinct_on && !scalar && self.d.chance(8);
        let mut sql = String::new();
        if !with.is_empty() {
            sql.push_str(&format!("WITH {}{} ", if recursive { "RECURSIVE " } else { "" }, with.join(", ")));
        }
        let head = if distinct_on { format!("DISTINCT ON ({first}) ") } else if distinct { "DISTINCT ".to_string() } else { String::new() };
        sql.push_str(&format!("SELECT {head}{}", items.join(", ")));
        if !from.is_empty() {
            sql.push_str(&format!(" FROM {from}"));
        }
        if let Some(f) = filter {
            sql.push_str(&format!(" WHERE {f}"));
        }
        if let Some(keys) = grouped {
            if !keys.is_empty() {
                let listed = keys.iter().map(|k| k.0.clone()).collect::<Vec<_>>().join(", ");
                // Grouping sets add rows that group by fewer keys, a NULL standing in each key left out.
                let sets = f.grouping_sets && self.d.chance(30);
                let by = match self.dialect {
                    Dialect::Postgres if sets => match self.d.weighted(&[2, 1, 1]) {
                        0 => format!("ROLLUP ({listed})"),
                        1 => format!("CUBE ({listed})"),
                        _ => format!("GROUPING SETS (({listed}), ())"),
                    },
                    Dialect::Mysql if sets => format!("{listed} WITH ROLLUP"),
                    Dialect::Clickhouse if sets => match self.d.weighted(&[2, 1, 1]) {
                        0 => format!("{listed} WITH ROLLUP"),
                        1 => format!("{listed} WITH CUBE"),
                        _ => format!("GROUPING SETS (({listed}), ())"),
                    },
                    _ => listed,
                };
                sql.push_str(&format!(" GROUP BY {by}"));
            }
            if (self.dialect != Dialect::Sqlite || !keys.is_empty()) && self.d.chance(20) {
                let h = self.condition(&cx, 1);
                sql.push_str(&format!(" HAVING {h}"));
            }
        }
        let mut plain = with.is_empty();
        let mut ordered = false;
        if (distinct_on || self.d.chance(if depth == 0 { 30 } else { 10 })) && !columns.is_empty() {
            let n = self.d.count(1, 2).min(columns.len());
            let mut order = Vec::new();
            for k in 0..n {
                let c = if distinct_on && k == 0 { 1 } else { self.d.index(columns.len()) + 1 };
                let mut item = format!("{c}");
                if self.d.chance(30) {
                    item.push_str(" DESC");
                }
                if self.dialect != Dialect::Mysql && self.d.chance(20) {
                    item.push_str(if self.d.chance(50) { " NULLS FIRST" } else { " NULLS LAST" });
                }
                order.push(item);
            }
            sql.push_str(&format!(" ORDER BY {}", order.join(", ")));
            plain = false;
            ordered = true;
        }
        if scalar && grouped.is_none() {
            sql.push_str(" LIMIT 1");
            plain = false;
        } else if self.d.chance(if depth == 0 { 12 } else { 6 }) {
            plain = false;
            if ordered && self.dialect == Dialect::Postgres && self.d.chance(20) {
                // Every row that ties with the last one kept is kept too.
                sql.push_str(" FETCH FIRST 1 ROWS WITH TIES");
                return Query { sql, columns, plain };
            }
            let limit = match self.d.weighted(&[5, 2, 1, 2]) {
                0 => "1".to_string(),
                1 => "3".to_string(),
                2 => "0".to_string(),
                _ if self.dialect == Dialect::Clickhouse || self.no_params || !f.param => "1".to_string(),
                _ => {
                    self.params += 1;
                    format!(":p{}", self.params)
                }
            };
            sql.push_str(&format!(" LIMIT {limit}"));
            if self.d.chance(20) {
                sql.push_str(" OFFSET 1");
            }
        }
        Query { sql, columns, plain }
    }

    /// A condition that always holds, as a join written with no condition takes it.
    fn truth(&self) -> &'static str {
        match self.dialect {
            Dialect::Sqlite => "1",
            Dialect::Clickhouse => "1 = 1",
            _ => "true",
        }
    }

    /// A recursive WITH query: one number counted up to 3 from where each row of a table, or 1,
    /// starts it, beside a value the rows carry along.
    fn recursive(&mut self, name: &str, sources: &[Source]) -> (String, Vec<(String, Sort)>) {
        let start: Vec<&Source> = sources.iter().filter(|s| s.columns.iter().any(|c| c.1 == Int)).collect();
        let anchor = if !start.is_empty() && self.d.chance(70) {
            let s = *self.d.pick(&start);
            let ints: Vec<&(String, Sort)> = s.columns.iter().filter(|c| c.1 == Int).collect();
            let (c, _) = *self.d.pick(&ints);
            let carried = s.columns.iter().find(|c| c.1 == Text).map(|c| format!("r.{}", c.0)).unwrap_or_else(|| self.null(Text));
            format!("SELECT r.{c}, {carried} FROM {} AS r", s.name)
        } else {
            let t = self.literal(Text);
            format!("SELECT 1, {t}")
        };
        let step = match self.dialect {
            Dialect::Mysql => format!("SELECT c0 + 1, CONCAT(c1, 'x') FROM {name} WHERE c0 < 3"),
            _ => format!("SELECT c0 + 1, c1 || 'x' FROM {name} WHERE c0 < 3"),
        };
        let all = if self.d.chance(70) { "UNION ALL" } else { "UNION" };
        (format!("{name}(c0, c1) AS ({anchor} {all} {step})"), vec![("c0".into(), Int), ("c1".into(), Text)])
    }

    /// A FROM item, with an alias of its own: a table, a view or a WITH query, a derived table, a
    /// VALUES list, a table function, or a LATERAL subquery. The last two may read the items
    /// before them, and the third value says whether this one does.
    fn from_item(&mut self, sources: &[Source], scope: &[Rel], outer: &[Rel], depth: u32) -> (String, Rel, bool) {
        let alias = self.alias();
        let f = self.f;
        let lateral_ok = !scope.is_empty() && depth < 2;
        let kind = self.d.weighted(&[70, if depth < 2 && f.subquery { 8 } else { 0 }, if f.values { 5 } else { 0 }, if f.table_function { 8 } else { 0 }, if f.lateral && f.subquery && lateral_ok { 5 } else { 0 }]);
        match kind {
            1 => {
                let q = self.select(None, &[], sources, depth + 1, false);
                (format!("({}) AS {alias}", q.sql), Rel { alias, columns: q.columns }, false)
            }
            2 => {
                let n = self.d.count(1, 3);
                let sorts: Vec<Sort> = (0..n).map(|_| self.sort_of(&[Int, Text, Bool, Dec, Date, Json])).collect();
                let rows = self.d.count(1, 3);
                let empty: Vec<Rel> = Vec::new();
                let cx = Cx { scope: &empty, grouped: None, window: false, plain: false, sources };
                let mut lines = Vec::new();
                for _ in 0..rows {
                    let vals: Vec<String> = sorts.iter().map(|&s| match self.d.weighted(&[5, 2, 2]) {
                        0 => self.literal(s),
                        1 if self.f.null => self.null(s),
                        _ => self.expr(s, &cx, 2),
                    }).collect();
                    lines.push(vals);
                }
                let names: Vec<String> = (0..n).map(|i| format!("c{i}")).collect();
                let columns: Vec<(String, Sort)> = names.iter().cloned().zip(sorts).collect();
                let text = match self.dialect {
                    Dialect::Mysql => format!("(VALUES {}) AS {alias}({})", lines.iter().map(|l| format!("ROW({})", l.join(", "))).collect::<Vec<_>>().join(", "), names.join(", ")),
                    Dialect::Sqlite => format!("(SELECT {} FROM (VALUES {})) AS {alias}", (0..n).map(|i| format!("column{} AS c{i}", i + 1)).collect::<Vec<_>>().join(", "), lines.iter().map(|l| format!("({})", l.join(", "))).collect::<Vec<_>>().join(", ")),
                    _ => format!("(VALUES {}) AS {alias}({})", lines.iter().map(|l| format!("({})", l.join(", "))).collect::<Vec<_>>().join(", "), names.join(", ")),
                };
                (text, Rel { alias, columns }, false)
            }
            3 => {
                // Its arguments may read the items before it, which every dialect but ClickHouse takes.
                let mut reach: Vec<Rel> = outer.to_vec();
                if self.dialect != Dialect::Clickhouse {
                    reach.extend(scope.iter().cloned());
                }
                let cx = Cx { scope: &reach, grouped: None, window: false, plain: false, sources };
                let (text, columns) = self.table_function(&alias, &cx);
                (text, Rel { alias, columns }, !scope.is_empty() && self.dialect != Dialect::Clickhouse)
            }
            4 => {
                let mut reach: Vec<Rel> = outer.to_vec();
                reach.extend(scope.iter().cloned());
                let q = self.select(None, &reach, sources, depth + 1, false);
                (format!("LATERAL ({}) AS {alias}", q.sql), Rel { alias, columns: q.columns }, true)
            }
            _ => {
                let s = self.d.pick(sources).clone();
                (format!("{} AS {alias}", s.name), Rel { alias, columns: s.columns }, false)
            }
        }
    }

    /// A function that gives rows, as a FROM item: its text with the alias, and its columns.
    fn table_function(&mut self, alias: &str, cx: &Cx) -> (String, Vec<(String, Sort)>) {
        let c = |names: &[(&str, Sort)]| names.iter().map(|(n, s)| (n.to_string(), *s)).collect::<Vec<_>>();
        match self.dialect {
            Dialect::Postgres => match self.d.index(9) {
                0 => {
                    let n = self.expr(Int, cx, 2);
                    (format!("generate_series(1, least({n}, 3)) AS {alias}(c0)"), c(&[("c0", Int)]))
                }
                1 => (format!("unnest({}) AS {alias}(c0)", self.expr(IntArray, cx, 2)), c(&[("c0", Int)])),
                2 => (format!("unnest({}) WITH ORDINALITY AS {alias}(c0, c1)", self.expr(TextArray, cx, 2)), c(&[("c0", Text), ("c1", Int)])),
                3 => (format!("jsonb_array_elements({}) AS {alias}(c0)", self.expr(Json, cx, 2)), c(&[("c0", Json)])),
                4 => (format!("jsonb_each({}) AS {alias}(c0, c1)", self.expr(Json, cx, 2)), c(&[("c0", Text), ("c1", Json)])),
                5 => (format!("jsonb_each_text({}) AS {alias}(c0, c1)", self.expr(Json, cx, 2)), c(&[("c0", Text), ("c1", Text)])),
                6 => (format!("jsonb_to_recordset({}) AS {alias}(c0 int4, c1 text)", self.expr(Json, cx, 2)), c(&[("c0", Int), ("c1", Text)])),
                7 => (format!("jsonb_path_query({}, '$.*') AS {alias}(c0)", self.expr(Json, cx, 2)), c(&[("c0", Json)])),
                _ => (format!("string_to_table({}, ',') AS {alias}(c0)", self.expr(Text, cx, 2)), c(&[("c0", Text)])),
            },
            Dialect::Sqlite => {
                let f = *self.d.pick(&["json_each", "json_tree"]);
                let doc = self.expr(Json, cx, 2);
                let path = if self.d.chance(30) { ", '$.a'" } else { "" };
                (format!("{f}({doc}{path}) AS {alias}"), c(&[("key", Text), ("value", Text), ("type", Text), ("atom", Text), ("id", Int), ("fullkey", Text)]))
            }
            Dialect::Mysql => {
                let doc = self.expr(Json, cx, 2);
                let path = *self.d.pick(&["'$[*]'", "'$.*'", "'$'"]);
                let options = [("c0", "FOR ORDINALITY", Int), ("c1", "INT PATH '$.a'", Int), ("c2", "VARCHAR(8) PATH '$'", Text), ("c3", "INT EXISTS PATH '$.b'", Int), ("c4", "JSON PATH '$.a'", Json), ("c5", "DECIMAL(5,1) PATH '$'", Dec)];
                let n = self.d.count(1, 3);
                let mut chosen: Vec<(String, Sort)> = Vec::new();
                let mut defs = Vec::new();
                for _ in 0..n {
                    let (name, def, sort) = *self.d.pick(&options);
                    if chosen.iter().any(|(c, _)| c == name) {
                        continue;
                    }
                    let tail = if def.contains(" PATH ") && !def.contains("EXISTS") {
                        *self.d.pick(&["", " NULL ON EMPTY", " DEFAULT '7' ON EMPTY", " NULL ON ERROR", " ERROR ON EMPTY"])
                    } else {
                        ""
                    };
                    defs.push(format!("{name} {def}{tail}"));
                    chosen.push((name.to_string(), sort));
                }
                (format!("JSON_TABLE({doc}, {path} COLUMNS ({})) AS {alias}", defs.join(", ")), chosen)
            }
            Dialect::Clickhouse => {
                let n = self.d.count(0, 3);
                (format!("numbers({n}) AS {alias}"), c(&[("number", Int)]))
            }
        }
    }

    /// A join's ON (or USING): an equality of a column of the new relation and one before it of the same sort, perhaps with more.
    fn join_condition(&mut self, scope: &[Rel], rel: &Rel, sources: &[Source], using: bool) -> String {
        let pairs: Vec<(String, String, String)> = rel
            .columns
            .iter()
            .flat_map(|(c, s)| scope.iter().flat_map(move |r| r.columns.iter().filter(move |(_, t)| t == s && !matches!(s, Json | Bytes | IntArray | TextArray)).map(move |(d, _)| (format!("{}.{d}", r.alias), format!("{}.{c}", rel.alias), c.clone()))))
            .collect();
        if pairs.is_empty() {
            return match self.dialect {
                Dialect::Clickhouse => "ON 1 = 1".into(),
                Dialect::Sqlite => "ON 1".into(),
                _ => "ON true".into(),
            };
        }
        let (a, b, name) = self.d.pick(&pairs).clone();
        // USING where both sides name the column alike and the left has one relation.
        if using && scope.len() == 1 && a.ends_with(&format!(".{name}")) && self.dialect != Dialect::Clickhouse && self.d.chance(15) {
            return format!("USING ({name})");
        }
        let mut on = format!("ON {a} = {b}");
        if self.dialect != Dialect::Clickhouse && self.d.chance(20) {
            let mut both = scope.to_vec();
            both.push(rel.clone());
            let cx = Cx { scope: &both, grouped: None, window: false, plain: true, sources };
            on.push_str(&format!(" AND {}", self.condition(&cx, 2)));
        }
        on
    }

    /// A WHERE, often one the engine narrows by: a key equal to a value, a column not NULL.
    fn where_clause(&mut self, cx: &Cx, scope: &[Rel], depth: u32) -> String {
        match self.d.weighted(&[40, 20, 20]) {
            0 => self.condition(cx, depth.min(1)),
            1 => {
                let r = self.d.pick(scope).clone();
                let (c, s) = self.d.pick(&r.columns).clone();
                let v = if self.d.chance(50) { self.param(s) } else { self.literal(s) };
                format!("{} = {v}", qualified(&r.alias, &c))
            }
            _ => {
                let r = self.d.pick(scope).clone();
                let (c, _) = self.d.pick(&r.columns).clone();
                format!("{} IS NOT NULL", qualified(&r.alias, &c))
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Statements
    // -----------------------------------------------------------------------------------------

    /// One statement over the schema: a query, or a write.
    pub fn statement(&mut self, schema: &Schema) -> String {
        self.f = schema.features;
        let sources = schema.sources();
        let writes = match self.dialect {
            Dialect::Clickhouse => 8,
            Dialect::Mysql => 15,
            _ => 22,
        };
        if !schema.tables.is_empty() && self.f.write && self.d.chance(writes) {
            return self.write(schema, &sources);
        }
        self.select(None, &[], &sources, 0, false).sql
    }

    fn write(&mut self, schema: &Schema, sources: &[Source]) -> String {
        let t = self.d.pick(&schema.tables).clone();
        let alias = match self.dialect {
            Dialect::Postgres => "w",
            Dialect::Sqlite => "",
            _ => &t.name,
        };
        let rel = Rel { alias: alias.to_string(), columns: t.columns.iter().map(|c| (c.name.clone(), c.sort)).collect() };
        let mut scope = vec![rel];
        let kind = if self.dialect == Dialect::Clickhouse { 0 } else { self.d.weighted(&[5, 2, 3, 2]) };
        // On Postgres an UPDATE may read another relation (FROM) and a DELETE another (USING),
        // whose rows join the target's: the item and the condition that joins it.
        let mut joined: Option<(String, String)> = None;
        if self.dialect == Dialect::Postgres && kind >= 2 && self.d.chance(25) {
            let (text, other, _) = self.from_item(sources, &[], &[], 1);
            let on = self.join_condition(&scope, &other, sources, false);
            joined = Some((text, on.strip_prefix("ON ").unwrap_or(&on).to_string()));
            scope.push(other);
        }
        let cx = Cx { scope: &scope, grouped: None, window: false, plain: false, sources };
        let empty: Vec<Rel> = Vec::new();
        let values_cx = Cx { scope: &empty, grouped: None, window: false, plain: false, sources };
        let writable: Vec<&Column> = t.columns.iter().filter(|c| !c.generated).collect();
        self.written = true;
        let sql = match kind {
            // INSERT … VALUES, every column that needs a value given one.
            0 | 1 => {
                let given: Vec<&Column> = writable.iter().copied().filter(|c| !c.defaulted || self.d.chance(50)).collect();
                let names: Vec<String> = given.iter().map(|c| c.name.clone()).collect();
                let target = if alias == "w" { format!("{} AS w", t.name) } else { t.name.clone() };
                let body = if kind == 1 && self.dialect != Dialect::Clickhouse {
                    let sorts: Vec<Sort> = given.iter().map(|c| c.sort).collect();
                    let q = self.select(Some(&sorts), &[], sources, 1, false);
                    q.sql
                } else {
                    let rows = self.d.count(1, 2);
                    let rows: Vec<String> = (0..rows)
                        .map(|_| {
                            let vals: Vec<String> = given.iter().map(|c| if self.d.chance(55) { self.param(c.sort) } else { self.expr(c.sort, &values_cx, 2) }).collect();
                            format!("({})", vals.join(", "))
                        })
                        .collect();
                    format!("VALUES {}", rows.join(", "))
                };
                let mut sql = format!("INSERT INTO {target} ({}) {body}", names.join(", "));
                if self.d.chance(30) && !t.key.is_empty() {
                    let keyed: Vec<String> = t.key.iter().map(|&k| t.columns[k].name.clone()).collect();
                    let set: Vec<&&Column> = given.iter().filter(|c| !t.key.iter().any(|&k| t.columns[k].name == c.name)).collect();
                    match self.dialect {
                        Dialect::Mysql => {
                            if let Some(c) = set.first() {
                                sql.push_str(&format!(" ON DUPLICATE KEY UPDATE {0} = VALUES({0})", c.name));
                            }
                        }
                        Dialect::Postgres | Dialect::Sqlite => {
                            if kind == 1 && self.dialect == Dialect::Sqlite {
                                // SQLite reads an upsert after a SELECT only with a WHERE.
                                sql.push_str(" WHERE true");
                            }
                            match set.first() {
                                Some(c) if self.d.chance(60) => sql.push_str(&format!(" ON CONFLICT ({}) DO UPDATE SET {1} = excluded.{1}", keyed.join(", "), c.name)),
                                _ => sql.push_str(" ON CONFLICT DO NOTHING"),
                            }
                        }
                        Dialect::Clickhouse => {}
                    }
                }
                sql
            }
            2 => {
                let n = self.d.count(1, 2).min(writable.len()).max(1);
                let mut sets = Vec::new();
                for c in writable.iter().take(n) {
                    let v = self.expr(c.sort, &Cx { plain: false, ..cx }, 2);
                    sets.push(format!("{} = {v}", c.name));
                }
                if sets.is_empty() {
                    return self.select(None, &[], sources, 0, false).sql;
                }
                let target = if alias == "w" { format!("{} AS w", t.name) } else { t.name.clone() };
                let mut sql = format!("UPDATE {target} SET {}", sets.join(", "));
                let mut conditions: Vec<String> = Vec::new();
                if let Some((item, on)) = &joined {
                    sql.push_str(&format!(" FROM {item}"));
                    conditions.push(on.clone());
                }
                if self.d.chance(70) {
                    conditions.push(self.where_clause(&cx, &scope, 1));
                }
                if !conditions.is_empty() {
                    sql.push_str(&format!(" WHERE {}", conditions.join(" AND ")));
                }
                sql
            }
            _ => {
                let target = if alias == "w" { format!("{} AS w", t.name) } else { t.name.clone() };
                let mut sql = format!("DELETE FROM {target}");
                let mut conditions: Vec<String> = Vec::new();
                if let Some((item, on)) = &joined {
                    sql.push_str(&format!(" USING {item}"));
                    conditions.push(on.clone());
                }
                if self.d.chance(75) {
                    conditions.push(self.where_clause(&cx, &scope, 1));
                }
                if !conditions.is_empty() {
                    sql.push_str(&format!(" WHERE {}", conditions.join(" AND ")));
                }
                sql
            }
        };
        self.written = false;
        let mut sql = sql;
        if matches!(self.dialect, Dialect::Postgres | Dialect::Sqlite) && self.d.chance(75) {
            if self.d.chance(15) {
                sql.push_str(" RETURNING *");
            } else {
                let n = self.d.count(1, 3);
                let items: Vec<String> = (0..n)
                    .map(|i| {
                        let s = self.sort_of(&[Int, Text, Json, Bool, Dec, Date]);
                        format!("{} AS c{i}", self.expr(s, &Cx { plain: true, ..cx }, 1))
                    })
                    .collect();
                sql.push_str(&format!(" RETURNING {}", items.join(", ")));
            }
        }
        sql
    }

    // -----------------------------------------------------------------------------------------
    // Schemas
    // -----------------------------------------------------------------------------------------

    pub fn schema(&mut self) -> Schema {
        let dialect = self.dialect;
        let features = Features::draw(self.d, dialect);
        self.f = features;
        let mut schema = Schema { dialect, tables: Vec::new(), views: Vec::new(), features };
        let n = self.d.count(1, 3);
        for t in 0..n {
            let table = self.table(t, &schema);
            schema.tables.push(table);
        }
        if self.d.chance(30) {
            let n = self.d.count(1, 2);
            for v in 0..n {
                let sources = schema.sources();
                self.no_params = true;
                let q = self.select(None, &[], &sources, 1, false);
                self.no_params = false;
                schema.views.push(View { name: format!("v{v}"), columns: q.columns, sql: q.sql });
            }
        }
        schema
    }

    fn table(&mut self, t: usize, schema: &Schema) -> Table {
        let dialect = self.dialect;
        let name = format!("t{t}");
        let strict = dialect != Dialect::Sqlite || self.d.chance(80);
        let menu: &[ColType] = if strict { types(dialect) } else { SQLITE_LOOSE };
        let ncols = self.d.count(1, 5);
        let mut columns: Vec<Column> = Vec::new();
        let mut body: Vec<String> = Vec::new();
        // The commonest types are the likeliest.
        let weights: Vec<u64> = (0..menu.len()).map(|i| if i < 4 { 6 } else { 2 }).collect();
        for c in 0..ncols {
            let ct = menu[self.d.weighted(&weights)];
            let not_null = self.d.chance(40);
            let col_name = format!("c{c}");
            let sort = ct.sort;
            let mut text = match dialect {
                Dialect::Clickhouse if !not_null && !ct.sql.starts_with("Array") && !ct.sql.starts_with("LowCardinality") => format!("{col_name} Nullable({})", ct.sql),
                Dialect::Clickhouse if !not_null && ct.sql.starts_with("LowCardinality") => format!("{col_name} LowCardinality(Nullable(String))"),
                _ => format!("{col_name} {}", ct.sql),
            };
            let not_null = not_null || dialect == Dialect::Clickhouse && ct.sql.starts_with("Array");
            if not_null && dialect != Dialect::Clickhouse {
                text.push_str(" NOT NULL");
            }
            let mut generated = false;
            let mut defaulted = false;
            if c > 0 && self.d.chance(10) && dialect != Dialect::Clickhouse {
                let scope = vec![Rel { alias: String::new(), columns: columns.iter().filter(|c| !c.generated).map(|c| (c.name.clone(), c.sort)).collect() }];
                let e = self.generated_expr(sort, &scope);
                let stored = dialect == Dialect::Postgres || self.d.chance(50);
                text = format!("{col_name} {} GENERATED ALWAYS AS ({e}) {}", if dialect == Dialect::Sqlite && !strict { "" } else { ct.sql }, if stored { "STORED" } else { "VIRTUAL" });
                if not_null {
                    text.push_str(" NOT NULL");
                }
                generated = true;
                defaulted = true;
            } else if self.d.chance(15) {
                let lit = self.literal(sort);
                match dialect {
                    Dialect::Mysql => text.push_str(&format!(" DEFAULT ({lit})")),
                    Dialect::Sqlite => text.push_str(&format!(" DEFAULT ({lit})")),
                    _ => text.push_str(&format!(" DEFAULT {lit}")),
                }
                defaulted = true;
            } else if dialect == Dialect::Clickhouse && c > 0 && self.d.chance(8) {
                // A column ClickHouse computes, which no write gives and `*` leaves out.
                let base = columns.iter().find(|x| x.sort == sort && !x.generated).map(|x| x.name.clone());
                if let Some(base) = base {
                    text = format!("{col_name} {} {} {base}", if not_null { ct.sql.to_string() } else { format!("Nullable({})", ct.sql) }, self.d.pick(&["MATERIALIZED", "ALIAS"]));
                    generated = true;
                    defaulted = true;
                }
            }
            body.push(text);
            columns.push(Column { name: col_name, ty: ct.sql.to_string(), sort, not_null, generated, defaulted });
        }
        // A foreign key to an earlier table's one-column key, as a column of the key's type. The
        // key is the table's constraint, not the column's: MySQL reads a column's REFERENCES and
        // makes no key of it. Only InnoDB keeps a foreign key, so on MySQL neither table is MEMORY.
        let mut referencing = false;
        if dialect != Dialect::Clickhouse && t > 0 && self.d.chance(25) {
            let parents: Vec<&Table> = schema.tables.iter().filter(|p| p.key.len() == 1 && !p.options.contains("MEMORY")).collect();
            if !parents.is_empty() {
                let p = *self.d.pick(&parents);
                let k = &p.columns[p.key[0]];
                let not_null = self.d.chance(50);
                let col_name = format!("r{t}");
                body.push(format!("{col_name} {}{}", k.ty, if not_null { " NOT NULL" } else { "" }));
                body.push(format!("FOREIGN KEY ({col_name}) REFERENCES {} ({})", p.name, k.name));
                columns.push(Column { name: col_name, ty: k.ty.clone(), sort: k.sort, not_null, generated: false, defaulted: false });
                referencing = true;
            }
        }
        let keyable: Vec<usize> = columns.iter().enumerate().filter(|(_, c)| !c.generated && menu.iter().chain(types(dialect)).any(|t| t.sql == c.ty && t.keyable)).map(|(i, _)| i).collect();
        let mut key = Vec::new();
        let mut after = Vec::new();
        let mut options = String::new();
        if dialect == Dialect::Clickhouse {
            let order: Vec<&Column> = columns.iter().filter(|c| c.not_null && !c.generated && !c.ty.starts_with("Array")).collect();
            options = match self.d.weighted(&[3, 2, 1]) {
                0 if !order.is_empty() => format!(" ENGINE = MergeTree ORDER BY {}", self.d.pick(&order).name),
                0 | 1 => " ENGINE = MergeTree ORDER BY tuple()".into(),
                _ => " ENGINE = Memory".into(),
            };
            if self.d.chance(15) {
                if let Some(c) = columns.iter().find(|c| c.sort == Int && !c.generated) {
                    body.push(format!("CONSTRAINT k{t} CHECK {} > -100", c.name));
                }
            }
            let rows = self.d.count(0, 4);
            let given: Vec<&Column> = columns.iter().filter(|c| !c.generated).collect();
            let mut values = Vec::new();
            for _ in 0..rows {
                let row: Vec<String> = given.iter().map(|c| if !c.not_null && self.d.chance(30) { "NULL".to_string() } else { self.column_literal(c) }).collect();
                values.push(format!("({})", row.join(", ")));
            }
            if !values.is_empty() {
                after.push(format!("INSERT INTO {name} ({}) VALUES {}", given.iter().map(|c| c.name.clone()).collect::<Vec<_>>().join(", "), values.join(", ")));
            }
            return Table { name, columns, key, body, options, after };
        }
        if !keyable.is_empty() && self.d.chance(60) {
            let first = keyable[self.d.weighted(&keyable.iter().enumerate().map(|(i, _)| if i == 0 { 6 } else { 1 }).collect::<Vec<_>>())];
            key.push(first);
            if keyable.len() > 1 && self.d.chance(15) {
                let second = *self.d.pick(&keyable);
                if second != first {
                    key.push(second);
                }
            }
            body.push(format!("PRIMARY KEY ({})", key.iter().map(|&k| columns[k].name.clone()).collect::<Vec<_>>().join(", ")));
            // Every dialect makes a key's columns NOT NULL, but SQLite's tables that are not STRICT.
            if dialect != Dialect::Sqlite || strict || (key.len() == 1 && columns[key[0]].ty == "INTEGER") {
                for &k in &key {
                    columns[k].not_null = true;
                }
            }
        }
        if !keyable.is_empty() && self.d.chance(30) {
            let c = *self.d.pick(&keyable);
            let col = columns[c].name.clone();
            match (dialect, self.d.weighted(&[4, 2, 1, 1])) {
                (_, 0) => body.push(format!("UNIQUE ({col})")),
                (Dialect::Postgres | Dialect::Sqlite, 1) => after.push(format!("CREATE UNIQUE INDEX u{t} ON {name} ({col}) WHERE {col} IS NOT NULL")),
                (Dialect::Postgres, 2) => body.push(format!("UNIQUE NULLS NOT DISTINCT ({col})")),
                (Dialect::Postgres | Dialect::Sqlite, 3) if columns[c].sort == Text => after.push(format!("CREATE UNIQUE INDEX u{t} ON {name} (lower({col}))")),
                (Dialect::Postgres | Dialect::Sqlite, _) if columns.iter().any(|x| x.sort == Int && x.name != col) => {
                    let other = columns.iter().find(|x| x.sort == Int && x.name != col).map(|x| x.name.clone()).unwrap_or_default();
                    after.push(format!("CREATE UNIQUE INDEX u{t} ON {name} ({col}) WHERE {other} > 0"));
                }
                _ => body.push(format!("UNIQUE ({col})")),
            }
        }
        if self.d.chance(20) {
            let c = self.d.index(columns.len());
            let col = &columns[c];
            let check = match (col.sort, self.d.weighted(&[2, 2, 1])) {
                (_, 0) => format!("{} IS NOT NULL", col.name),
                (Int | Dec | Float, _) => format!("{} > 0", col.name),
                (Text, _) => format!("{} <> ''", col.name),
                _ => format!("{} IS NOT NULL", col.name),
            };
            body.push(format!("CHECK ({check})"));
        }
        match dialect {
            Dialect::Sqlite if strict => {
                options = if !key.is_empty() && self.d.chance(15) { " STRICT, WITHOUT ROWID".into() } else { " STRICT".into() };
            }
            Dialect::Mysql if !referencing && self.d.chance(10) && columns.iter().all(|c| !matches!(c.sort, Json) && c.ty != "text") => options = " ENGINE = MEMORY".into(),
            _ => {}
        }
        Table { name, columns, key, body, options, after }
    }

    /// A value a ClickHouse table's row holds in the column.
    fn column_literal(&mut self, c: &Column) -> String {
        match c.ty.as_str() {
            "UInt32" | "UInt8" => self.d.pick(&["0", "1", "255"]).to_string(),
            "FixedString(3)" => self.d.pick(&["'abc'", "''", "'a'"]).to_string(),
            "Array(Int32)" => self.d.pick(&["[]", "[1, 2]", "[0]"]).to_string(),
            "Array(String)" => self.d.pick(&["[]", "['a']"]).to_string(),
            _ => self.literal(c.sort),
        }
    }

    /// A generated column's expression over the table's earlier columns.
    fn generated_expr(&mut self, want: Sort, scope: &[Rel]) -> String {
        let cx = Cx { scope, grouped: None, window: false, plain: true, sources: &[] };
        let cols = Self::columns(&cx, want);
        let base = if cols.is_empty() { self.literal(want) } else { self.d.pick(&cols).clone() };
        // The column names stand bare in a table's own expression.
        let base = base.trim_start_matches('.').to_string();
        match (want, self.d.weighted(&[3, 2, 2])) {
            (Int | Dec | Float, 1) => format!("{base} + 1"),
            (Text, 1) => match self.dialect {
                Dialect::Mysql => format!("CONCAT({base}, 'x')"),
                _ => format!("{base} || 'x'"),
            },
            (_, 2) => format!("CASE WHEN {base} IS NULL THEN NULL ELSE {base} END"),
            _ => base,
        }
    }
}

/// A query, and the sorts of its columns. `plain` where it has no WITH, ORDER BY or LIMIT, so
/// that SQLite can take it as a compound's arm.
pub struct Query {
    pub sql: String,
    pub columns: Vec<(String, Sort)>,
    plain: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_dialect_draws_schemas_and_statements() {
        for dialect in [Dialect::Postgres, Dialect::Mysql, Dialect::Sqlite, Dialect::Clickhouse] {
            for seed in 0..200 {
                let mut d = Draw::random(seed);
                let mut g = Gen::new(&mut d, dialect);
                let schema = g.schema();
                assert!(!schema.setup().is_empty());
                for _ in 0..5 {
                    let s = g.statement(&schema);
                    assert!(!s.is_empty());
                }
            }
            // The empty tape draws the simplest case.
            let mut d = Draw::replay(&[]);
            let mut g = Gen::new(&mut d, dialect);
            let schema = g.schema();
            let s = g.statement(&schema);
            assert!(s.starts_with("SELECT"), "{s}");
        }
    }
}
