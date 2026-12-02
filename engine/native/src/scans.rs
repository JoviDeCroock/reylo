//! The tables a statement reads every row of where an index could narrow the read: the database's
//! own plan of the statement, read for a table it scans whole to filter, or to join to rows another
//! table narrows. Nothing here runs the statement, and the plan needs no rows in the tables, so it
//! reads the same on an empty development database as on a full one.
//!
//! A plan's shape alone doesn't say that an index is missing: the planner also reads a table whole
//! where it judges that cheaper, as it hashes a join over a whole index or keeps a generic plan for
//! an optional filter. So each table a plan reads whole is a candidate, kept only where the catalog
//! confirms it: the condition compares a column of the table in a way an index serves, and no index
//! on the table starts with such a column. A condition no index could serve (`status <> :s`) is no
//! finding either.
//!
//! Each database's plan says it its own way, so each is read by its own function here, over the
//! plan as its server wrote it, and each session runs its database's `explain`
//! ([`crate::postgres::Session::scans`] and its siblings). An `order by` no index serves is not
//! reported: Postgres plans a sort above an index scan that already returns the rows in order, so
//! its plan doesn't say reliably whether an index could serve one.

use serde_json::Value;
use std::collections::HashMap;

/// A table the statement reads every row of, and the condition no index serves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scan {
    /// The table, as the plan names it: a partition's, its partitioned table.
    pub table: String,
    /// The name the statement gives the table, where the plan says it and it differs from the
    /// table's (Postgres, MySQL).
    pub alias: Option<String>,
    /// Whether the condition joins the table to another, rather than filtering its own rows.
    pub join: bool,
    /// The condition, as the database writes it, with each parameter as the statement writes it
    /// (Postgres); none where the plan holds no text of it.
    pub condition: Option<String>,
    /// The table's columns the condition reads, where the plan names them and not the condition
    /// (SQLite, MySQL).
    pub columns: Vec<String>,
}

impl Scan {
    /// What the scan says, naming the database as `database` (`Postgres`): "Postgres reads every
    /// row of calls: no index serves its filter status = :status".
    pub fn message(&self, database: &str) -> String {
        let what = if self.join { "its join on" } else { "its filter" };
        let on = match (&self.condition, self.columns.as_slice()) {
            (Some(condition), _) => format!("{what} {condition}"),
            (None, []) => what.trim_end_matches(" on").to_string(),
            (None, columns) if self.join => format!("{what} {}", columns.join(", ")),
            (None, columns) => format!("{what} on {}", columns.join(", ")),
        };
        format!("{database} reads every row of {}: no index serves {on}", self.table)
    }

    /// The name the statement reads the table by: its alias, or its own name.
    pub fn named(&self) -> &str {
        self.alias.as_deref().unwrap_or(&self.table)
    }
}

/// What the plan of one statement says: each table it reads whole, and where and why the database
/// stopped planning it short of its end, where it did (MySQL, at a key lookup that found no row),
/// in words that follow "stopped planning <file>".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Planned {
    pub scans: Vec<Scan>,
    pub unchecked: Option<String>,
}

/// Adds each scan to the analysis's notes, which the type check shows in the query's hover and
/// which fail nothing: the type check has no level below an error. A statement with a diagnostic
/// is left as it is.
pub fn note(analysis: &mut reylo_engine_core::api::Analysis, scans: &[Scan], database: &str) {
    if !analysis.diagnostics.is_empty() {
        return;
    }
    for scan in scans {
        let note = format!("{}.", scan.message(database));
        if !analysis.notes.contains(&note) {
            analysis.notes.push(note);
        }
    }
}

/// Keeps one of each scan, in the order the plan gave them: a table the plan reads twice by one
/// condition (a partition each, or a subquery planned twice) is one finding.
fn distinct(scans: Vec<Scan>) -> Vec<Scan> {
    let mut out: Vec<Scan> = Vec::new();
    for scan in scans {
        if !out.contains(&scan) {
            out.push(scan);
        }
    }
    out
}

/// What a Postgres plan's tables are, from the catalog: each relation's partitioned table; the
/// first column of each index on it that serves a filter on that column, a valid btree index over
/// every row (not a partial one, a hash or a GIN index); and the first column of every index by its
/// name. A key is a schema and a name; an index on an expression has no first column.
#[derive(Clone, Debug, Default)]
pub struct PgCatalog {
    pub roots: HashMap<(String, String), (String, String)>,
    pub leading: HashMap<(String, String), Vec<String>>,
    pub index_leading: HashMap<(String, String), String>,
    /// The columns, by schema, relation and name, whose type is text already, so that a cast of
    /// one to `text` still reads through its index.
    pub textual: std::collections::HashSet<(String, String, String)>,
}

/// The relations a Postgres plan reads, by schema and name, which [`PgCatalog`] is read for.
pub fn postgres_relations(plan: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    fn walk(node: &Value, out: &mut Vec<(String, String)>) {
        if let (Some(schema), Some(name)) = (node["Schema"].as_str(), node["Relation Name"].as_str()) {
            let key = (schema.to_string(), name.to_string());
            if !out.contains(&key) {
                out.push(key);
            }
        }
        for child in node["Plans"].as_array().map(Vec::as_slice).unwrap_or_default() {
            walk(child, out);
        }
    }
    walk(plan.get(0).and_then(|p| p.get("Plan")).unwrap_or(plan), &mut out);
    out
}

/// The scans of a Postgres plan, `explain (verbose, format json)`'s answer, planned with
/// sequential scans off and for any values of the parameters (a generic plan), so that a sequential
/// scan, or an index read from end to end, is one the planner found no index to narrow. Each is
/// held to the catalog (the module's comment). A table read whole to filter it is a finding; one
/// read whole to join it, where the other side of the join is narrowed by a condition of its own;
/// one read whole with nothing to narrow it by (`select … from calls`) is the statement's own ask.
/// `placeholders` maps each `$n` of the plan to the placeholder the statement wrote.
pub fn postgres(plan: &Value, placeholders: &HashMap<String, String>, catalog: &PgCatalog) -> Vec<Scan> {
    let mut out = Vec::new();
    let root = plan.get(0).and_then(|p| p.get("Plan")).unwrap_or(plan);
    postgres_node(root, placeholders, catalog, &mut out);
    distinct(out)
}

fn postgres_node(node: &Value, placeholders: &HashMap<String, String>, catalog: &PgCatalog, out: &mut Vec<Scan>) {
    let children = node["Plans"].as_array().map(Vec::as_slice).unwrap_or_default();
    // A table read whole to filter it, or through an index whose first column its condition
    // leaves out, which reads the whole index.
    if whole(node, catalog) {
        for condition in ["Filter", "Index Cond", "Recheck Cond"].iter().filter_map(|k| node[*k].as_str()) {
            if let Some(scan) = postgres_scan(node, condition, None, placeholders, catalog) {
                out.push(scan);
            }
        }
    }
    let kind = node["Node Type"].as_str().unwrap_or_default();
    if (kind.ends_with("Join") || kind == "Nested Loop") && children.len() == 2 {
        if let Some(condition) = ["Hash Cond", "Merge Cond", "Join Filter"].iter().find_map(|k| node[*k].as_str()) {
            // A side whose every row the join keeps (an outer join's preserved side) is read whole
            // by the statement's own ask.
            let sides: &[(usize, usize)] = match node["Join Type"].as_str().unwrap_or("Inner") {
                "Left" | "Anti" => &[(1, 0)],
                "Right" | "Right Anti" => &[(0, 1)],
                "Full" => &[],
                _ => &[(0, 1), (1, 0)],
            };
            for (side, other) in sides.iter().map(|&(s, o)| (&children[s], &children[o])) {
                if let Some(scan) = beneath(side, catalog) {
                    if narrowed(other) {
                        if let Some(found) = postgres_scan(scan, condition, Some(true), placeholders, catalog) {
                            out.push(found);
                        }
                    }
                }
            }
        }
    }
    for child in children {
        postgres_node(child, placeholders, catalog, out);
    }
}

/// The finding of a scan node read whole by `condition`, if the catalog confirms it: the condition
/// compares a column of the node's table as an index could serve, and no index on the table
/// starts with one. `join` says it's a join's condition; else it's a join where the condition reads
/// another table too.
fn postgres_scan(node: &Value, condition: &str, join: Option<bool>, placeholders: &HashMap<String, String>, catalog: &PgCatalog) -> Option<Scan> {
    let relation = node["Relation Name"].as_str()?;
    let schema = node["Schema"].as_str().unwrap_or_default();
    // A system catalog takes no index of the user's.
    if schema == "pg_catalog" || schema == "information_schema" {
        return None;
    }
    let alias = node["Alias"].as_str().unwrap_or(relation);
    let tokens = pg_tokens(condition);
    let mine = |c: &Compared| c.alias.as_deref().is_none_or(|a| a == alias);
    if !compared(&tokens).iter().any(mine) {
        return None;
    }
    let key = (schema.to_string(), relation.to_string());
    let leading = catalog.leading.get(&key).map(Vec::as_slice).unwrap_or_default();
    let indexed = |c: &Compared| mine(c) && c.bare && leading.contains(&c.column) && (!c.cast || catalog.textual.contains(&(key.0.clone(), key.1.clone(), c.column.clone())));
    let reads = |t: &[Tok]| column_refs(t).iter().any(|(a, _)| a.as_deref().is_none_or(|a| a == alias));
    if served(&tokens, &reads, &|t: &[Tok]| compared(t).iter().any(&indexed)) {
        return None;
    }
    let join = join.unwrap_or_else(|| column_refs(&tokens).iter().any(|(a, _)| a.as_deref().is_some_and(|a| a != alias)));
    // A partition read through its partitioned table is reported as that table, under the name the
    // statement gave it, which Postgres numbers for each partition (`ev_1`); one the statement
    // names itself keeps its own.
    let (root, named) = match catalog.roots.get(&key).map(|(_, root)| root.clone()).filter(|root| root != relation && alias != relation) {
        Some(root) => (root, alias.rsplit_once('_').filter(|(_, n)| n.bytes().all(|b| b.is_ascii_digit())).map_or(alias, |(a, _)| a)),
        None => (relation.to_string(), alias),
    };
    let mut text = condition.to_string();
    // A filter reads its own table's columns, which need no name before them.
    if !join {
        for prefix in [format!("{alias}."), format!("\"{alias}\".")] {
            text = strip_prefix_words(&text, &prefix);
        }
    }
    Some(Scan { table: root.clone(), alias: Some(named.to_string()).filter(|a| *a != root), join, condition: Some(written(&text, placeholders)), columns: Vec::new() })
}

/// `text` without `prefix` where it starts a name, not where it ends one (`c.` in `calls.c.x`).
fn strip_prefix_words(text: &str, prefix: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(prefix) {
        let before = rest[..at].chars().next_back();
        let starts = before.is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '.' || c == '"' || c == '$'));
        out.push_str(&rest[..at]);
        if !starts {
            out.push_str(prefix);
        }
        rest = &rest[at + prefix.len()..];
    }
    out.push_str(rest);
    out
}

/// Whether a scan node reads its table every row: a sequential scan; an index scan with no index
/// condition, or one that doesn't compare the index's first column, which reads the whole index;
/// or a bitmap scan built from such an index scan.
fn whole(node: &Value, catalog: &PgCatalog) -> bool {
    if node["Relation Name"].is_null() {
        return false;
    }
    match node["Node Type"].as_str().unwrap_or_default() {
        "Seq Scan" => true,
        "Index Scan" | "Index Only Scan" => !narrows_index(node, catalog),
        "Bitmap Heap Scan" => whole_bitmap(node, catalog),
        _ => false,
    }
}

/// Whether an index scan's condition compares the index's first column, so it reads part of it.
/// An index on an expression, whose first column the catalog doesn't name, is taken at its word.
fn narrows_index(node: &Value, catalog: &PgCatalog) -> bool {
    let Some(condition) = node["Index Cond"].as_str() else { return false };
    let schema = node["Schema"].as_str().unwrap_or_default().to_string();
    let index = node["Index Name"].as_str().unwrap_or_default().to_string();
    match catalog.index_leading.get(&(schema, index)) {
        Some(first) => column_refs(&pg_tokens(condition)).iter().any(|(_, c)| c == first),
        None => true,
    }
}

/// Whether a bitmap scan reads an index whole: its bitmap index scan doesn't narrow it, any branch
/// of an OR of them doesn't, or every branch of an AND doesn't.
fn whole_bitmap(node: &Value, catalog: &PgCatalog) -> bool {
    fn whole_index(p: &Value, heap: &Value, catalog: &PgCatalog) -> bool {
        let children = p["Plans"].as_array().map(Vec::as_slice).unwrap_or_default();
        match p["Node Type"].as_str().unwrap_or_default() {
            "Bitmap Index Scan" => !narrows_index(&Value::Object(with_schema(p, heap)), catalog),
            "BitmapAnd" => children.iter().all(|c| whole_index(c, heap, catalog)),
            _ => children.iter().any(|c| whole_index(c, heap, catalog)),
        }
    }
    node["Plans"].as_array().is_some_and(|plans| plans.iter().any(|p| whole_index(p, node, catalog)))
}

/// A bitmap index scan node, which names no schema, with its heap scan's.
fn with_schema(index: &Value, heap: &Value) -> serde_json::Map<String, Value> {
    let mut out = index.as_object().cloned().unwrap_or_default();
    out.entry("Schema").or_insert_with(|| heap["Schema"].clone());
    out
}

/// The scan that reads a join's side whole, through nodes that only pass its rows on (a hash, a
/// sort, a materialization), never through another join.
fn beneath<'p>(node: &'p Value, catalog: &PgCatalog) -> Option<&'p Value> {
    if whole(node, catalog) {
        return Some(node);
    }
    let kind = node["Node Type"].as_str()?;
    let children = node["Plans"].as_array()?;
    if node["Relation Name"].is_null() && children.len() == 1 && !kind.ends_with("Join") && kind != "Nested Loop" {
        beneath(&children[0], catalog)
    } else {
        None
    }
}

/// Whether a side of a join reads only some of its rows: a scan in it whose own condition (a filter
/// or an index condition) reads its own table alone, as a parameter or a constant narrows it, not
/// another table's row as a join's lookup does.
fn narrowed(node: &Value) -> bool {
    let alias = node["Alias"].as_str();
    let own = |condition: &str| {
        let refs = column_refs(&pg_tokens(condition));
        !refs.is_empty() && refs.iter().all(|(a, _)| a.is_none() || a.as_deref() == alias)
    };
    let here = alias.is_some() && ["Index Cond", "Recheck Cond", "Filter"].iter().any(|k| node[*k].as_str().is_some_and(own));
    here || node["Plans"].as_array().is_some_and(|plans| plans.iter().any(narrowed))
}

/// A token of a condition as Postgres writes it in a plan.
#[derive(Clone, Debug, PartialEq)]
enum Tok {
    /// A name, unquoted (as written) or quoted (its text).
    Name(String),
    Dot,
    Open,
    Close,
    /// `::`
    Cast,
    /// An operator, or another mark (`,`, `[`, `]`).
    Op(String),
    /// A parameter, a number or a string.
    Value,
}

fn pg_tokens(text: &str) -> Vec<Tok> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c == '"' {
            let mut name = String::new();
            i += 1;
            while i < chars.len() {
                if chars[i] == '"' {
                    if chars.get(i + 1) == Some(&'"') {
                        name.push('"');
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                name.push(chars[i]);
                i += 1;
            }
            out.push(Tok::Name(name));
        } else if c == '\'' {
            i += 1;
            while i < chars.len() {
                if chars[i] == '\'' {
                    if chars.get(i + 1) == Some(&'\'') {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push(Tok::Value);
        } else if c == '$' || c.is_ascii_digit() {
            i += 1;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            out.push(Tok::Value);
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$') {
                i += 1;
            }
            out.push(Tok::Name(chars[start..i].iter().collect()));
        } else if c == '.' {
            out.push(Tok::Dot);
            i += 1;
        } else if c == '(' {
            out.push(Tok::Open);
            i += 1;
        } else if c == ')' {
            out.push(Tok::Close);
            i += 1;
        } else if c == ':' && chars.get(i + 1) == Some(&':') {
            out.push(Tok::Cast);
            i += 2;
        } else if c == ',' || c == '[' || c == ']' {
            out.push(Tok::Op(c.to_string()));
            i += 1;
        } else {
            let start = i;
            while i < chars.len() && "+-*/<>=~!@#%^&|`?".contains(chars[i]) {
                i += 1;
            }
            if i == start {
                i += 1;
            }
            out.push(Tok::Op(chars[start..i].iter().collect()));
        }
    }
    out
}

/// The words Postgres writes in a condition that are no column.
const KEYWORDS: [&str; 18] = ["AND", "OR", "NOT", "IS", "NULL", "TRUE", "FALSE", "ANY", "ALL", "ARRAY", "CASE", "WHEN", "THEN", "ELSE", "END", "IN", "DISTINCT", "FROM"];

/// The comparisons a btree index serves, and the null test `IS NULL`. Not `<>`, `IS DISTINCT FROM`,
/// `NOT IN` or a pattern, which a btree serves only for a prefix the plan can't show, nor another
/// kind of index's operators, which [`PgCatalog::leading`] doesn't hold.
const INDEXABLE: [&str; 6] = ["=", "<", ">", "<=", ">=", "IS"];

/// The types a column may be cast to in a plan and still read through its index: a `varchar` or
/// `char` column compared as `text`.
const SAME_INDEX: [&str; 6] = ["text", "character", "varchar", "bpchar", "name", "citext"];

/// Whether an index serves a condition, read as its AND's and OR's nest: an AND where an index
/// serves any of its terms, an OR where one serves every branch that reads the table (as a bitmap
/// scan of each would; a branch that reads none of it, as `$1 IS NULL` of an optional filter, is
/// the generic plan's, and a known value drops it), and a comparison where `leaf` says so.
fn served(tokens: &[Tok], reads: &dyn Fn(&[Tok]) -> bool, leaf: &dyn Fn(&[Tok]) -> bool) -> bool {
    let tokens = unwrapped(tokens);
    let ors = split_at(tokens, "OR");
    if ors.len() > 1 {
        let reading: Vec<&[Tok]> = ors.into_iter().filter(|b| reads(b)).collect();
        return !reading.is_empty() && reading.iter().all(|b| served(b, reads, leaf));
    }
    let ands = split_at(tokens, "AND");
    if ands.len() > 1 {
        return ands.iter().any(|t| served(t, reads, leaf));
    }
    leaf(tokens)
}

/// A condition without the parentheses around the whole of it.
fn unwrapped(mut tokens: &[Tok]) -> &[Tok] {
    while tokens.first() == Some(&Tok::Open) && tokens.last() == Some(&Tok::Close) && {
        let mut depth = 0;
        tokens.iter().enumerate().all(|(i, t)| {
            match t {
                Tok::Open => depth += 1,
                Tok::Close => depth -= 1,
                _ => {}
            }
            depth > 0 || i == tokens.len() - 1
        })
    } {
        tokens = &tokens[1..tokens.len() - 1];
    }
    tokens
}

/// A condition's parts at its top level, split at a word (`OR`, `AND`).
fn split_at<'t>(tokens: &'t [Tok], word: &str) -> Vec<&'t [Tok]> {
    let mut out = Vec::new();
    let (mut depth, mut from) = (0, 0);
    for (i, t) in tokens.iter().enumerate() {
        match t {
            Tok::Open => depth += 1,
            Tok::Close => depth -= 1,
            Tok::Name(w) if depth == 0 && w == word => {
                out.push(&tokens[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(&tokens[from..]);
    out
}

/// A column a condition compares with an operator an index serves: bare, as an index on the column
/// serves it (`status = $1`, or a cast of it, `(status)::text = $1`), or inside an expression, as
/// only an index on the expression would (`lower(name) = $1`).
#[derive(Clone, Debug, PartialEq)]
struct Compared {
    alias: Option<String>,
    column: String,
    bare: bool,
    /// Whether the bare column is cast to a text type, which reads through its index only where
    /// the column is text already ([`PgCatalog::textual`]).
    cast: bool,
}

/// Each column reference of a condition: a name not followed by `(` (a function) or `.` (its
/// table), with the table's name where it has one.
fn column_refs(tokens: &[Tok]) -> Vec<(Option<String>, String)> {
    let mut out = Vec::new();
    for i in 0..tokens.len() {
        if let Some((alias, column, _)) = column_at(tokens, i) {
            out.push((alias, column));
        }
    }
    out
}

/// The column reference that starts at `i`, and the index just past it; none where `i` holds a
/// keyword, a function's name, a type after `::`, or the middle of a qualified name.
fn column_at(tokens: &[Tok], i: usize) -> Option<(Option<String>, String, usize)> {
    let Tok::Name(first) = &tokens[i] else { return None };
    if i > 0 && matches!(tokens[i - 1], Tok::Dot | Tok::Cast) {
        return None;
    }
    if matches!(tokens.get(i + 1), Some(Tok::Dot)) {
        let Some(Tok::Name(second)) = tokens.get(i + 2) else { return None };
        if matches!(tokens.get(i + 3), Some(Tok::Open | Tok::Dot)) {
            return None;
        }
        return Some((Some(first.clone()), second.clone(), i + 3));
    }
    if matches!(tokens.get(i + 1), Some(Tok::Open)) || KEYWORDS.contains(&first.as_str()) {
        return None;
    }
    Some((None, first.clone(), i + 1))
}

/// Each column the condition compares as an index could serve ([`Compared`]).
fn compared(tokens: &[Tok]) -> Vec<Compared> {
    // Whether each token is inside a group a NOT negates, as `NOT (ANY (…))` writes `NOT IN`.
    let mut negated = Vec::with_capacity(tokens.len());
    let mut groups: Vec<bool> = Vec::new();
    for (i, t) in tokens.iter().enumerate() {
        let inside = groups.last().copied().unwrap_or(false);
        match t {
            Tok::Open => groups.push(inside || (i > 0 && tokens[i - 1] == Tok::Name("NOT".into()))),
            Tok::Close => {
                groups.pop();
            }
            _ => {}
        }
        negated.push(inside);
    }
    let mut out = Vec::new();
    for (i, t) in tokens.iter().enumerate() {
        let op = match t {
            Tok::Op(op) => op.as_str(),
            // `IS NULL`, not `IS NOT NULL` or `IS DISTINCT FROM`.
            Tok::Name(word) if word == "IS" && tokens.get(i + 1) == Some(&Tok::Name("NULL".into())) => "IS",
            _ => continue,
        };
        if !INDEXABLE.contains(&op) || negated[i] {
            continue;
        }
        let (left, right) = (operand(tokens, i, false), operand(tokens, i, true));
        // Two columns of one row, compared with each other, which no index on either narrows.
        if let ([l], [r]) = (left.as_slice(), right.as_slice()) {
            if l.alias == r.alias {
                continue;
            }
        }
        out.extend(left);
        out.extend(right);
    }
    out
}

/// The columns of the operand on one side of the operator at `at`: bare where the operand is a
/// column alone, under casts and parentheses, and inside an expression otherwise.
fn operand(tokens: &[Tok], at: usize, right: bool) -> Vec<Compared> {
    // The operand's tokens: back to the operator, `(`, `,`, AND or OR at its own depth, or on to them.
    let mut depth = 0i32;
    let (start, end) = if right {
        let mut j = at + 1;
        while j < tokens.len() {
            match &tokens[j] {
                Tok::Open => depth += 1,
                Tok::Close if depth == 0 => break,
                Tok::Close => depth -= 1,
                Tok::Op(o) if depth == 0 && (o == "," || INDEXABLE.contains(&o.as_str()) || o == "<>") => break,
                Tok::Name(w) if depth == 0 && (w == "AND" || w == "OR") => break,
                _ => {}
            }
            j += 1;
        }
        (at + 1, j)
    } else {
        let mut j = at;
        while j > 0 {
            match &tokens[j - 1] {
                Tok::Close => depth += 1,
                Tok::Open if depth == 0 => break,
                Tok::Open => depth -= 1,
                Tok::Op(o) if depth == 0 && (o == "," || INDEXABLE.contains(&o.as_str()) || o == "<>") => break,
                Tok::Name(w) if depth == 0 && (w == "AND" || w == "OR" || w == "NOT") => break,
                _ => {}
            }
            j -= 1;
        }
        (j, at)
    };
    let side = &tokens[start..end];
    let refs: Vec<(Option<String>, String, usize, usize)> = (0..side.len()).filter_map(|i| column_at(side, i).map(|(a, c, past)| (a, c, i, past))).collect();
    // Bare: one column, and around it only parentheses and casts to a text type.
    let mut cast = false;
    let bare = refs.len() == 1 && {
        let (_, _, begin, past) = &refs[0];
        side[..*begin].iter().all(|t| *t == Tok::Open) && {
            let mut k = *past;
            let mut ok = true;
            while k < side.len() {
                match (&side[k], side.get(k + 1)) {
                    (Tok::Close, _) => k += 1,
                    (Tok::Cast, Some(Tok::Name(name))) if SAME_INDEX.contains(&name.as_str()) => {
                        cast = true;
                        k += 2;
                        // A type of more than one word, or an array of it.
                        while matches!(side.get(k), Some(Tok::Name(_)) | Some(Tok::Op(_))) && !matches!(side.get(k), Some(Tok::Op(o)) if o != "[" && o != "]") {
                            k += 1;
                        }
                    }
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            ok
        }
    };
    refs.into_iter().map(|(alias, column, _, _)| Compared { alias, column, bare, cast: bare && cast }).collect()
}

/// Each `$n` of a Postgres statement's rewritten text, and the placeholder the statement wrote
/// there (`:status`), its `::type` left off.
pub fn placeholders(sql: &str, rewritten: &reylo_engine_core::lex::Rewritten) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for &(os, oe, rs, re) in &rewritten.spans {
        let (Some(original), Some(text)) = (sql.get(os..oe), rewritten.sql.get(rs..re)) else { continue };
        let number: String = text.chars().take_while(|c| *c == '$' || c.is_ascii_digit()).collect();
        if number.len() > 1 {
            out.entry(number).or_insert_with(|| original.split("::").next().unwrap_or(original).trim_end().to_string());
        }
    }
    out
}

/// A condition as the plan writes it, its outer parentheses dropped and each `$n` outside a string
/// written as the statement wrote its placeholder.
fn written(condition: &str, placeholders: &HashMap<String, String>) -> String {
    let condition = condition.strip_prefix('(').and_then(|c| c.strip_suffix(')')).filter(|inner| balanced(inner)).unwrap_or(condition);
    let mut out = String::with_capacity(condition.len());
    let mut chars = condition.char_indices().peekable();
    let mut quoted = false;
    while let Some((i, c)) = chars.next() {
        if c == '\'' {
            quoted = !quoted;
        }
        if !quoted && c == '$' && chars.peek().is_some_and(|(_, d)| d.is_ascii_digit()) {
            let mut end = i + 1;
            while let Some((j, d)) = chars.peek().copied().filter(|(_, d)| d.is_ascii_digit()) {
                end = j + d.len_utf8();
                chars.next();
            }
            let number = &condition[i..end];
            out.push_str(placeholders.get(number).map_or(number, String::as_str));
        } else {
            out.push(c);
        }
    }
    out
}

/// Whether a text's parentheses pair up, so that parentheses around it can be dropped.
fn balanced(text: &str) -> bool {
    let mut depth = 0i32;
    for c in text.chars() {
        depth += match c {
            '(' => 1,
            ')' => -1,
            _ => 0,
        };
        if depth < 0 {
            return false;
        }
    }
    depth == 0
}

/// One instruction of a SQLite program, as `explain` lists it.
#[derive(Clone, Debug)]
pub struct Op {
    pub addr: i64,
    pub opcode: String,
    pub p1: i64,
    pub p2: i64,
    pub p3: i64,
}

/// What a cursor of a SQLite program reads: a table, or an index of one, and its columns in the
/// order its records hold them, which is the order `Column` counts.
#[derive(Clone, Debug)]
pub struct Btree {
    pub table: String,
    pub columns: Vec<String>,
    /// Whether it is an index of the table, rather than the table itself.
    pub index: bool,
}

/// What a SQLite program's cursors read, by database and root page, and the first column of each
/// index on each table.
#[derive(Clone, Debug, Default)]
pub struct SqliteCatalog {
    pub roots: HashMap<(i64, i64), Btree>,
    pub leading: HashMap<String, Vec<String>>,
}

/// The tests that skip a row unless a comparison an index serves holds: `Ne` skips the rows not
/// equal, as `=` compiles, the order tests a range, and `NotNull` the rows `is null` doesn't keep.
/// Not `Eq`, which skips the equal rows, as `<>` compiles; nor `IsNull`, which a join's lookup
/// makes before it looks a row up; nor a
/// truth test of an expression (`like`, a function's result); nor a lookup in a temporary table,
/// as `distinct` makes.
const TESTS: [&str; 6] = ["Ne", "Lt", "Le", "Gt", "Ge", "NotNull"];

/// The tests an OR's earlier branches make, each jumping forward in the loop's body when it holds.
const BRANCHES: [&str; 8] = ["Eq", "Ne", "Lt", "Le", "Gt", "Ge", "IsNull", "NotNull"];

/// The scans of a SQLite program, `explain`'s answer. SQLite's `explain query plan` writes `SCAN
/// calls` for a table it reads whole whether it filters the rows or not, so the program is read
/// instead: a loop that starts at a table's (or an index's) first row and goes to its next, and
/// that skips a row on a test ([`TESTS`]), reads the table whole to filter it. Each test is traced
/// back through its registers to the column it compares, read bare or through a function. The loop
/// is held to the catalog, as the module's comment says: it is reported unless an index starts
/// with a column one of its tests compares bare. A test that compares another table's column is a
/// join. A table SQLite builds an automatic index of, for a join, is a join no index serves, on the
/// columns `explain query plan` names for it (`automatic`, one list per automatic index, in the
/// program's order).
pub fn sqlite(ops: &[Op], automatic: &[Vec<String>], catalog: &SqliteCatalog) -> Vec<Scan> {
    let mut opened: HashMap<i64, &Btree> = HashMap::new();
    for op in ops.iter().filter(|o| o.opcode == "OpenRead" || o.opcode == "OpenWrite") {
        if let Some(b) = catalog.roots.get(&(op.p3, op.p2)) {
            opened.insert(op.p1, b);
        }
    }
    let autoindexes: Vec<i64> = ops.iter().filter(|o| o.opcode == "OpenAutoindex").map(|o| o.p1).collect();
    let loop_of = |start: &Op| ops.iter().find(|o| o.addr > start.addr && (o.opcode == "Next" || o.opcode == "Prev") && o.p1 == start.p1).map(|n| (start.addr, n.addr));
    let loops: Vec<(i64, i64, i64)> = ops.iter().filter(|o| o.opcode == "Rewind" || o.opcode == "Last").filter_map(|s| loop_of(s).map(|(a, b)| (s.p1, a, b))).collect();
    // The last instruction before `at` that writes register `reg`.
    let writer = |reg: i64, at: i64| ops.iter().filter(|o| o.addr < at && writes(o) == Some(reg)).last();
    let mut out = Vec::new();
    let mut built = 0;
    for &(cursor, from, to) in &loops {
        let nested: Vec<(i64, i64)> = loops.iter().filter(|&&(_, a, b)| a > from && b < to).map(|&(_, a, b)| (a, b)).collect();
        let own = |o: &&Op| o.addr > from && o.addr < to && !nested.iter().any(|&(a, b)| o.addr > a && o.addr < b);
        // The loop that fills an automatic index, in its own body rather than a loop inside it,
        // counted whatever it reads, so that each takes its own list of columns.
        if ops.iter().filter(own).any(|o| o.opcode == "IdxInsert" && autoindexes.contains(&o.p1)) {
            let columns = automatic.get(built).cloned().unwrap_or_default();
            built += 1;
            if let Some(read) = opened.get(&cursor).filter(|r| !r.table.starts_with("sqlite_")) {
                out.push(Scan { table: read.table.clone(), alias: None, join: true, condition: None, columns });
            }
            continue;
        }
        let Some(read) = opened.get(&cursor).filter(|r| !r.table.starts_with("sqlite_")) else { continue };
        // The cursors on this loop's row: its own, and the table's behind an index the loop reads
        // (`DeferredSeek`); another cursor on the same table, as a self-join opens, is another row.
        // A table read through an index is looked up by the row's own key: by its rowid from the
        // index (`IdxRowid`), or, `WITHOUT ROWID`, by the key the index holds (`NotFound`). A seek
        // by another value, as a self-join's lookup of the other row, is another row.
        let same_table = |c: i64| opened.get(&c).is_some_and(|b| b.table == read.table);
        let own_key = |seek: &Op| match seek.opcode.as_str() {
            "NotFound" | "Found" => read.index,
            _ => writer(seek.p3, seek.addr).is_some_and(|w| w.opcode == "IdxRowid" && w.p1 == cursor),
        };
        let rows: Vec<i64> = std::iter::once(cursor)
            .chain(ops.iter().filter(own).filter(|o| o.opcode == "DeferredSeek" && o.p1 == cursor).map(|o| o.p3))
            .chain(ops.iter().filter(own).filter(|o| matches!(o.opcode.as_str(), "NotFound" | "NotExists" | "SeekRowid" | "Found") && o.p1 != cursor && same_table(o.p1) && own_key(o)).map(|o| o.p1))
            .collect();
        // The tests that skip a row, and, where the condition is an OR, the earlier branches'
        // tests, which jump forward into the body when they hold.
        let skips: Vec<&Op> = ops.iter().filter(own).filter(|o| TESTS.contains(&o.opcode.as_str()) && o.p2 == to).collect();
        let Some(last) = skips.iter().map(|o| o.addr).max() else { continue };
        let branches: Vec<&Op> = ops.iter().filter(own).filter(|o| BRANCHES.contains(&o.opcode.as_str()) && o.addr < last && o.p2 > o.addr && o.p2 < to).collect();
        // Each test's columns of this table, read bare or through a function, and whether it reads
        // another table's.
        let read_test = |test: &Op| -> (Vec<(String, bool)>, bool, bool) {
            let mut mine = Vec::new();
            let mut other = false;
            let regs: &[i64] = if test.opcode == "NotNull" || test.opcode == "IsNull" { &[test.p1] } else { &[test.p1, test.p3] };
            for &reg in regs {
                let (column, is_bare) = match writer(reg, test.addr) {
                    Some(w) if w.opcode == "Column" => (Some(w), true),
                    Some(w) if w.opcode == "Function" || w.opcode == "PureFunc" => (writer(w.p2, w.addr).filter(|c| c.opcode == "Column"), false),
                    _ => (None, false),
                };
                let Some(c) = column else { continue };
                let Some(b) = opened.get(&c.p1) else { continue };
                let Some(name) = usize::try_from(c.p2).ok().and_then(|k| b.columns.get(k)) else { continue };
                if rows.contains(&c.p1) {
                    mine.push((name.clone(), is_bare));
                } else {
                    other = true;
                }
            }
            // Two columns of one row, compared with each other, which no index on either narrows.
            let same_row = mine.len() == 2;
            if same_row {
                mine.clear();
            }
            (mine, other, same_row)
        };
        let leading = catalog.leading.get(&read.table).map(Vec::as_slice).unwrap_or_default();
        let served = |cols: &[(String, bool)]| cols.iter().any(|(c, bare)| *bare && leading.contains(c));
        let (mut columns, mut join) = (Vec::new(), false);
        for (cols, other, _) in skips.iter().chain(&branches).map(|t| read_test(t)) {
            columns.extend(cols.into_iter().map(|(c, _)| c));
            join |= other;
        }
        let columns = unique(columns);
        // An AND is served by an index on any of its terms. An OR's branches run from its first
        // test to where they meet, the furthest a branch jumps to, and the OR is served only by an
        // index on each; a test outside them is a term of the AND around it.
        let reading = |tests: &[&Op]| -> Vec<Vec<(String, bool)>> { tests.iter().map(|t| read_test(t).0).filter(|cols| !cols.is_empty()).collect() };
        // An AND is served by an index on any of its terms. An OR's arms are the tests its branches
        // can jump over, from a branch to where it lands, grouped where their spans overlap; an OR
        // is served only by an index on each arm. A branch jumps where its comparison holds, so a
        // `Ne` or `NotNull` there is `<>` or `is not null`, which no index serves: an OR with such
        // an arm is a term no index could serve, and no finding of its own.
        let mut spans: Vec<(i64, i64, bool)> = Vec::new();
        let mut sorted: Vec<&&Op> = branches.iter().collect();
        sorted.sort_by_key(|b| b.addr);
        for b in sorted {
            let unservable = b.opcode == "Ne" || b.opcode == "NotNull";
            match spans.last_mut() {
                Some(last) if b.addr < last.1 => {
                    last.1 = last.1.max(b.p2);
                    last.2 |= unservable;
                }
                _ => spans.push((b.addr, b.p2, unservable)),
            }
        }
        let tests: Vec<&Op> = skips.iter().chain(&branches).copied().collect();
        let terms: Vec<&Op> = tests.iter().copied().filter(|t| !spans.iter().any(|&(from, to, _)| t.addr >= from && t.addr < to)).collect();
        let mut parts: Vec<bool> = reading(&terms).iter().map(|cols| served(cols)).collect();
        for &(from, to, unservable) in &spans {
            let span: Vec<&Op> = tests.iter().copied().filter(|t| t.addr >= from && t.addr < to).collect();
            // An arm comparing two columns of one row is one no index serves, as `<>` is.
            let unservable = unservable || span.iter().any(|t| read_test(t).2);
            let arms = reading(&span);
            if !unservable && !arms.is_empty() {
                parts.push(arms.iter().all(|cols| served(cols)));
            }
        }
        let is_served = parts.is_empty() || parts.iter().any(|served| *served);
        if columns.is_empty() || is_served {
            continue;
        }
        out.push(Scan { table: read.table.clone(), alias: None, join, condition: None, columns });
    }
    distinct(out)
}

/// The register an instruction writes.
fn writes(op: &Op) -> Option<i64> {
    match op.opcode.as_str() {
        "Column" | "Function" | "PureFunc" => Some(op.p3),
        "Variable" | "Copy" | "SCopy" | "Integer" | "String8" | "Null" | "IdxRowid" | "Rowid" => Some(op.p2),
        _ => None,
    }
}

fn unique(names: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in names {
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// The columns of each automatic index `explain query plan` lists, `(name=? AND kind=?)`, in order.
pub fn sqlite_automatic(details: &[String]) -> Vec<Vec<String>> {
    details
        .iter()
        .filter_map(|d| {
            let at = d.find(" USING AUTOMATIC ")?;
            let open = d[at..].find('(')? + at;
            let close = d[open..].find(')')? + open;
            Some(d[open + 1..close].split(" AND ").map(|t| t.split(['=', '<', '>']).next().unwrap_or(t).trim().to_string()).collect())
        })
        .collect()
}

/// The scans of a MySQL plan, `explain format=json`'s answer. MySQL plans with the parameters'
/// values, and reads every row of a table by `"access_type": "ALL"`, or `"index"` for an index read
/// end to end, with its condition in `attached_condition`. On a table with few rows it may read
/// all of it even where an index serves the condition, so a table is reported only where no index
/// on it starts with a column the condition compares (held to the catalog, as the module's comment
/// says). `tables` maps each name the plan gives a table to the table, and `leading` each table's
/// indexes to their first column. A plan MySQL cut short at a key lookup that found no row says
/// nothing of the tables after it, which `unchecked` says.
pub fn mysql(plan: &Value, tables: &HashMap<String, (String, String)>, leading: &HashMap<(String, String), HashMap<String, String>>) -> Planned {
    let mut out = Vec::new();
    let mut unchecked = None;
    mysql_node(plan, tables, leading, &mut out, &mut unchecked);
    Planned { scans: distinct(out), unchecked }
}

fn mysql_node(node: &Value, tables: &HashMap<String, (String, String)>, leading: &HashMap<(String, String), HashMap<String, String>>, out: &mut Vec<Scan>, unchecked: &mut Option<String>) {
    match node {
        Value::Array(items) => items.iter().for_each(|v| mysql_node(v, tables, leading, out, unchecked)),
        Value::Object(fields) => {
            if let Some(message) = node["message"].as_str() {
                if message.contains("const table") || message.starts_with("Impossible WHERE") {
                    *unchecked = Some("at a key lookup that found no row, so the tables joined after it weren't checked".to_string());
                }
            }
            if let (Some(name), Some(access), Some(condition)) = (node["table_name"].as_str(), node["access_type"].as_str(), node["attached_condition"].as_str()) {
                // A table the rewritten statement doesn't name (a derived table) has no indexes to read.
                let key = tables.get(name).cloned();
                let system = key.as_ref().is_some_and(|(db, _)| ["mysql", "information_schema", "performance_schema", "sys"].contains(&db.as_str()));
                if (access == "ALL" || access == "index") && !system && key.is_some() {
                    let key = key.unwrap_or_default();
                    let table = key.1.clone();
                    let firsts: Vec<&String> = leading.get(&key).map(|keys| keys.values().collect()).unwrap_or_default();
                    let refs = mysql_columns(condition);
                    let mine: Vec<&(String, String, bool)> = refs.iter().filter(|(t, _, indexable)| t == name && *indexable).collect();
                    // Served as the condition's AND's and OR's nest ([`mysql_served`]).
                    let served = mysql_served(condition, name, &firsts);
                    if !mine.is_empty() && !served {
                        let columns = unique(mine.iter().map(|(_, c, _)| c.clone()).collect());
                        let alias = Some(name.to_string()).filter(|n| *n != table);
                        out.push(Scan { table, alias, join: refs.iter().any(|(t, _, _)| t != name), condition: None, columns });
                    }
                }
            }
            fields.values().for_each(|v| mysql_node(v, tables, leading, out, unchecked));
        }
        _ => {}
    }
}

/// Whether an index serves a MySQL condition, read as its `and`'s and `or`'s nest, as [`served`]
/// reads Postgres's: an `and` where one serves any term, an `or` where one serves every branch that
/// compares a column of the table, a comparison where an index starts with its column.
fn mysql_served(condition: &str, table: &str, firsts: &[&String]) -> bool {
    let ors = mysql_split(condition, " or ");
    if ors.len() > 1 {
        let reading: Vec<&str> = ors.into_iter().filter(|b| mysql_columns(b).iter().any(|(t, _, i)| t == table && *i)).collect();
        return !reading.is_empty() && reading.iter().all(|b| mysql_served(b, table, firsts));
    }
    let ands = mysql_split(condition, " and ");
    if ands.len() > 1 {
        return ands.iter().any(|t| mysql_served(t, table, firsts));
    }
    mysql_columns(condition).iter().any(|(t, c, i)| t == table && *i && firsts.contains(&c))
}

/// A MySQL condition's parts at its top level, its parentheses dropped, split at a word (` or `).
fn mysql_split<'c>(condition: &'c str, word: &str) -> Vec<&'c str> {
    let mut text = condition.trim();
    while text.starts_with('(') && text.ends_with(')') && balanced(&text[1..text.len() - 1]) {
        text = &text[1..text.len() - 1];
    }
    let (mut out, mut depth, mut from, mut quoted) = (Vec::new(), 0i32, 0, None::<char>);
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match quoted {
            // A quote written twice, or after a backslash in a string, is the quote itself.
            Some(q) if c == q && chars.peek().map(|&(_, d)| d) == Some(q) => {
                chars.next();
            }
            Some('\'') if c == '\\' => {
                chars.next();
            }
            Some(q) if c == q => quoted = None,
            Some(_) => {}
            None if c == '\'' || c == '`' => quoted = Some(c),
            None if c == '(' => depth += 1,
            None if c == ')' => depth -= 1,
            None if depth == 0 && text[i..].starts_with(word) => {
                out.push(&text[from..i]);
                from = i + word.len();
                for _ in 1..word.chars().count() {
                    chars.next();
                }
            }
            None => {}
        }
    }
    out.push(&text[from..]);
    out
}

/// The comparisons beside a column that an index serves: equality, order, a range and a list, the
/// column on either side. Not `<>`, `like` or a function of the column.
const MYSQL_AFTER: [&str; 9] = [" = ", " < ", " > ", " <= ", " >= ", " <=> ", " between ", " in (", " is null"];
const MYSQL_BEFORE: [&str; 6] = [" = ", " < ", " > ", " <= ", " >= ", " <=> "];

/// The columns a MySQL condition reads, each with the name of its table and whether it is compared
/// bare as an index serves ([`MYSQL_AFTER`]): `` `db`.`t`.`c` ``, or `` `t`.`c` `` in a condition
/// MySQL writes without the database. A column MySQL tests only `is not null`, which it adds itself
/// to a join's columns, is none of the statement's conditions.
fn mysql_columns(condition: &str) -> Vec<(String, String, bool)> {
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut out = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut began = 0;
    let mut chars = condition.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if c == '`' {
            if names.is_empty() {
                began = at;
            }
            let mut name = String::new();
            let mut end = condition.len();
            while let Some((i, c)) = chars.next() {
                if c == '`' {
                    if chars.peek().map(|&(_, d)| d) == Some('`') {
                        chars.next();
                        name.push('`');
                        continue;
                    }
                    end = i + 1;
                    break;
                }
                name.push(c);
            }
            names.push(name);
            if chars.peek().map(|&(_, d)| d) == Some('.') {
                chars.next();
                continue;
            }
            let after = condition[end..].trim_start_matches(')');
            if names.len() >= 2 && !after.starts_with(" is not null") {
                let before = &condition[..began];
                let indexable = MYSQL_AFTER.iter().any(|op| condition[end..].starts_with(op)) || MYSQL_BEFORE.iter().any(|op| before.ends_with(op));
                out.push((names[names.len() - 2].clone(), names[names.len() - 1].clone(), indexable));
                spans.push((began, end));
            }
            names.clear();
        } else if c == '\'' {
            // A string literal, whose text is no name.
            while let Some((_, c)) = chars.next() {
                if c == '\\' {
                    chars.next();
                } else if c == '\'' {
                    if chars.peek().map(|&(_, d)| d) == Some('\'') {
                        chars.next();
                        continue;
                    }
                    break;
                }
            }
            names.clear();
        } else {
            names.clear();
        }
    }
    // Two columns of one row, compared with each other, which no index on either narrows.
    for k in 1..out.len() {
        let between = condition[spans[k - 1].1..spans[k].0].trim();
        if out[k - 1].0 == out[k].0 && MYSQL_BEFORE.iter().any(|op| op.trim() == between) {
            out[k - 1].2 = false;
            out[k].2 = false;
        }
    }
    out
}

/// The tables a MySQL statement names, each by the name the plan gives it, with its database, read
/// off the statement as MySQL rewrote it (the note `explain` leaves), where each table follows
/// `from`, `join`, `update`, `into` or a comma (or one of those and the parenthesis that opens a
/// join group) as `` `database`.`table` ``, and then its alias
/// where it has one.
pub fn mysql_aliases(rewritten: &str) -> HashMap<String, (String, String)> {
    // The text as names between backquotes and what comes between them.
    let mut pieces: Vec<(bool, String)> = Vec::new();
    let mut chars = rewritten.chars().peekable();
    let mut text = String::new();
    while let Some(c) = chars.next() {
        if c != '`' {
            text.push(c);
            continue;
        }
        pieces.push((false, std::mem::take(&mut text)));
        let mut name = String::new();
        while let Some(c) = chars.next() {
            if c == '`' {
                if chars.peek() == Some(&'`') {
                    chars.next();
                    name.push('`');
                    continue;
                }
                break;
            }
            name.push(c);
        }
        pieces.push((true, name));
    }
    pieces.push((false, text));
    let mut out = HashMap::new();
    for i in 1..pieces.len() {
        let at = |k: usize| pieces.get(i + k);
        let (Some((true, db)), Some((false, dot)), Some((true, table))) = (at(0), at(1), at(2)) else { continue };
        // A parenthesized join group opens with its first table, `join (`.
        let before = pieces[i - 1].1.trim_end().trim_end_matches('(').trim_end().to_ascii_lowercase();
        let after_table = ["from", "join", "update", "into", ","].iter().any(|w| before.ends_with(w));
        if dot != "." || !after_table || at(3).is_some_and(|(_, t)| t.starts_with('.')) {
            continue;
        }
        let alias = match (at(3), at(4), at(5)) {
            (Some((false, space)), Some((true, alias)), next) if space == " " && !next.is_some_and(|(_, t)| t.starts_with('.')) => alias.clone(),
            _ => table.clone(),
        };
        out.insert(alias, (db.clone(), table.clone()));
        out.entry(table.clone()).or_insert_with(|| (db.clone(), table.clone()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn placeholders(names: &[&str]) -> HashMap<String, String> {
        names.iter().enumerate().map(|(i, n)| (format!("${}", i + 1), format!(":{n}"))).collect()
    }

    /// The sample's catalog: `calls` with an index on `(workspace_id, at)`, `models` keyed by name,
    /// `workspaces` by id.
    fn catalog() -> PgCatalog {
        let key = |t: &str| ("public".to_string(), t.to_string());
        PgCatalog {
            roots: HashMap::new(),
            leading: [("calls", vec!["id", "workspace_id"]), ("models", vec!["name"]), ("workspaces", vec!["id"])].into_iter().map(|(t, c)| (key(t), c.into_iter().map(String::from).collect())).collect(),
            index_leading: [("calls_pkey", "id"), ("calls_workspace_id_at_idx", "workspace_id"), ("models_pkey", "name"), ("workspaces_pkey", "id")].into_iter().map(|(i, c)| (key(i), c.to_string())).collect(),
            textual: Default::default(),
        }
    }

    fn found(plan: &Value, names: &[&str]) -> Vec<String> {
        postgres(plan, &placeholders(names), &catalog()).iter().map(|s| s.message("Postgres")).collect()
    }

    #[test]
    fn a_postgres_filter_no_index_serves_is_reported_with_its_placeholders() {
        let plan = json!([{"Plan": {"Node Type": "Seq Scan", "Relation Name": "calls", "Schema": "public", "Alias": "calls", "Disabled": true, "Filter": "(calls.status = $1)"}}]);
        assert_eq!(found(&plan, &["status"]), ["Postgres reads every row of calls: no index serves its filter status = :status"]);
        // An expression no index serves, although an index starts with its column.
        let plan = json!([{"Plan": {"Node Type": "Seq Scan", "Relation Name": "models", "Schema": "public", "Alias": "models", "Filter": "(lower(models.name) = $1)"}}]);
        assert_eq!(found(&plan, &["name"]), ["Postgres reads every row of models: no index serves its filter lower(name) = :name"]);
    }

    #[test]
    fn a_postgres_join_to_a_narrowed_side_is_reported_and_an_index_read_whole_to_filter_too() {
        // `select m.provider, count(*) from models m join calls c on c.model = m.name where m.provider = $1 group by m.provider`, on Postgres 18.
        let plan = json!([{"Plan": {"Node Type": "Aggregate", "Plans": [{"Node Type": "Hash Join", "Hash Cond": "(c.model = m.name)", "Plans": [
            {"Node Type": "Seq Scan", "Relation Name": "calls", "Schema": "public", "Alias": "c", "Disabled": true},
            {"Node Type": "Hash", "Plans": [{"Node Type": "Index Scan", "Index Name": "models_pkey", "Relation Name": "models", "Schema": "public", "Alias": "m", "Filter": "(m.provider = $1)"}]}
        ]}]}}]);
        assert_eq!(found(&plan, &["provider"]), ["Postgres reads every row of calls: no index serves its join on c.model = m.name", "Postgres reads every row of models: no index serves its filter provider = :provider"]);
    }

    #[test]
    fn postgres_reports_nothing_an_index_serves_nothing_narrows_or_no_index_could_serve() {
        for (plan, why) in [
            (json!([{"Plan": {"Node Type": "Seq Scan", "Relation Name": "workspaces", "Schema": "public", "Alias": "workspaces"}}]), "the statement asks for every row"),
            (json!([{"Plan": {"Node Type": "Bitmap Heap Scan", "Relation Name": "calls", "Schema": "public", "Alias": "calls", "Recheck Cond": "(calls.workspace_id = $1)", "Plans": [{"Node Type": "Bitmap Index Scan", "Index Name": "calls_workspace_id_at_idx", "Index Cond": "(calls.workspace_id = $1)"}]}}]), "an index serves the filter"),
            (json!([{"Plan": {"Node Type": "Nested Loop", "Plans": [{"Node Type": "Index Scan", "Index Name": "calls_pkey", "Relation Name": "calls", "Schema": "public", "Alias": "c", "Index Cond": "(c.id = $1)"}, {"Node Type": "Index Scan", "Index Name": "models_pkey", "Relation Name": "models", "Schema": "public", "Alias": "m", "Index Cond": "(m.name = c.model)"}]}}]), "a join through a key"),
            (json!([{"Plan": {"Node Type": "Seq Scan", "Relation Name": "calls", "Schema": "public", "Alias": "calls", "Filter": "(($1 IS NULL) OR (calls.workspace_id = $1))"}}]), "an optional filter an index serves once the value is known"),
            (json!([{"Plan": {"Node Type": "Limit", "Plans": [{"Node Type": "Index Scan", "Index Name": "calls_pkey", "Relation Name": "calls", "Schema": "public", "Alias": "calls", "Filter": "(calls.workspace_id = $1)"}]}}]), "an index the planner passed over for the order"),
            (json!([{"Plan": {"Node Type": "Seq Scan", "Relation Name": "calls", "Schema": "public", "Alias": "calls", "Filter": "(calls.status <> $1)"}}]), "a condition no index serves"),
            // Three tables joined through keys, with nothing to narrow any: the statement asks for every row.
            (json!([{"Plan": {"Node Type": "Hash Join", "Hash Cond": "(c.model = m.name)", "Plans": [
                {"Node Type": "Merge Join", "Merge Cond": "(c.workspace_id = w.id)", "Plans": [{"Node Type": "Index Scan", "Index Name": "calls_workspace_id_at_idx", "Relation Name": "calls", "Schema": "public", "Alias": "c"}, {"Node Type": "Index Scan", "Index Name": "workspaces_pkey", "Relation Name": "workspaces", "Schema": "public", "Alias": "w"}]},
                {"Node Type": "Hash", "Plans": [{"Node Type": "Index Scan", "Index Name": "models_pkey", "Relation Name": "models", "Schema": "public", "Alias": "m"}]}
            ]}}]), "a join of every row"),
        ] {
            assert_eq!(found(&plan, &["x", "y"]), Vec::<String>::new(), "{why}: {plan}");
        }
    }

    #[test]
    fn an_index_whose_first_column_the_condition_leaves_out_is_read_whole() {
        // `select id from calls where at > $1`, on the index of (workspace_id, at).
        let plan = json!([{"Plan": {"Node Type": "Bitmap Heap Scan", "Relation Name": "calls", "Schema": "public", "Alias": "calls", "Recheck Cond": "(calls.at > $1)", "Plans": [{"Node Type": "Bitmap Index Scan", "Index Name": "calls_workspace_id_at_idx", "Index Cond": "(calls.at > $1)"}]}}]);
        assert_eq!(found(&plan, &["before"]), ["Postgres reads every row of calls: no index serves its filter at > :before"]);
    }

    #[test]
    fn a_partition_is_reported_once_as_its_partitioned_table() {
        let mut catalog = catalog();
        for n in 1..=3 {
            catalog.roots.insert(("public".into(), format!("ev_p{n}")), ("public".into(), "ev".into()));
        }
        let scan = |n: u32| json!({"Node Type": "Seq Scan", "Relation Name": format!("ev_p{n}"), "Schema": "public", "Alias": format!("ev_{n}"), "Filter": format!("(ev_{n}.kind = $1)")});
        let plan = json!([{"Plan": {"Node Type": "Append", "Plans": [scan(1), scan(2), scan(3)]}}]);
        let scans = postgres(&plan, &placeholders(&["kind"]), &catalog);
        assert_eq!(scans.iter().map(|s| (s.message("Postgres"), s.named().to_string())).collect::<Vec<_>>(), [("Postgres reads every row of ev: no index serves its filter kind = :kind".to_string(), "ev".to_string())]);
        // A partition the statement names itself is reported as itself.
        let plan = json!([{"Plan": {"Node Type": "Seq Scan", "Relation Name": "ev_p2", "Schema": "public", "Alias": "ev_p2", "Filter": "(ev_p2.kind = $1)"}}]);
        assert_eq!(postgres(&plan, &placeholders(&["kind"]), &catalog)[0].table, "ev_p2");
    }

    #[test]
    fn every_branch_of_an_or_that_reads_the_table_needs_an_index() {
        let seq = |filter: &str| json!([{"Plan": {"Node Type": "Seq Scan", "Relation Name": "calls", "Schema": "public", "Alias": "calls", "Filter": filter}}]);
        assert_eq!(found(&seq("((calls.workspace_id = $1) OR (calls.status = $2))"), &["w", "s"]), ["Postgres reads every row of calls: no index serves its filter (workspace_id = :w) OR (status = :s)"]);
        assert_eq!(found(&seq("((calls.workspace_id = $1) OR (calls.id = $2))"), &["w", "i"]), Vec::<String>::new());
        // An OR nested in an AND, one of whose branches no index serves, and an AND one term of which an index serves.
        assert_eq!(found(&seq("(((calls.workspace_id = $1) OR (calls.status = $2)) AND (calls.at > $3))"), &["w", "s", "a"]).len(), 1);
        assert_eq!(found(&seq("(((calls.workspace_id = $1) OR (calls.status = $2)) AND (calls.id = $3))"), &["w", "s", "i"]), Vec::<String>::new());
    }

    #[test]
    fn a_condition_no_btree_index_serves_is_no_finding_and_a_cast_to_another_type_is_one() {
        let seq = |filter: &str| json!([{"Plan": {"Node Type": "Seq Scan", "Relation Name": "calls", "Schema": "public", "Alias": "calls", "Filter": filter}}]);
        for filter in ["(calls.status IS DISTINCT FROM $1)", "(NOT (calls.status IS DISTINCT FROM $1))", "(NOT (ANY (calls.status = (hashed SubPlan 1).col1)))", "(calls.status ~~ $1)", "(calls.status IS NOT NULL)", "(calls.at > calls.created)"] {
            assert_eq!(found(&seq(filter), &["x"]), Vec::<String>::new(), "{filter}");
        }
        // A day of a timestamp, which an index of the timestamp doesn't serve.
        let mut catalog = catalog();
        catalog.leading.get_mut(&("public".to_string(), "calls".to_string())).unwrap().push("at".into());
        assert_eq!(postgres(&seq("((calls.at)::date = $1)"), &placeholders(&["day"]), &catalog).len(), 1);
        // A timestamp cast to text isn't the text its index orders; a varchar column cast to text is.
        assert_eq!(postgres(&seq("((calls.at)::text = $1)"), &placeholders(&["day"]), &catalog).len(), 1);
        catalog.textual.insert(("public".into(), "calls".into(), "at".into()));
        assert_eq!(postgres(&seq("((calls.at)::text = $1)"), &placeholders(&["day"]), &catalog), []);
    }

    #[test]
    fn an_outer_joins_preserved_side_is_no_finding_and_a_filter_hides_no_join() {
        let catalog = catalog();
        // `parents p left join children c on c.parent_id = p.id and c.label = $1`.
        let left = json!([{"Plan": {"Node Type": "Hash Join", "Join Type": "Left", "Hash Cond": "(c.model = m.name)", "Plans": [
            {"Node Type": "Seq Scan", "Relation Name": "calls", "Schema": "public", "Alias": "c"},
            {"Node Type": "Hash", "Plans": [{"Node Type": "Seq Scan", "Relation Name": "models", "Schema": "public", "Alias": "m", "Filter": "(m.provider = $1)"}]}
        ]}}]);
        assert_eq!(postgres(&left, &placeholders(&["p"]), &catalog).iter().map(|s| s.message("Postgres")).collect::<Vec<_>>(), ["Postgres reads every row of models: no index serves its filter provider = :p"]);
        // A scan whose own filter no index could serve is still read whole for its join.
        let inner = json!([{"Plan": {"Node Type": "Hash Join", "Join Type": "Inner", "Hash Cond": "(c.model = m.name)", "Plans": [
            {"Node Type": "Seq Scan", "Relation Name": "calls", "Schema": "public", "Alias": "c", "Filter": "(c.status <> $2)"},
            {"Node Type": "Hash", "Plans": [{"Node Type": "Index Scan", "Index Name": "models_pkey", "Relation Name": "models", "Schema": "public", "Alias": "m", "Index Cond": "(m.name <= $1)"}]}
        ]}}]);
        assert_eq!(postgres(&inner, &placeholders(&["a", "b"]), &catalog).iter().map(|s| s.message("Postgres")).collect::<Vec<_>>(), ["Postgres reads every row of calls: no index serves its join on c.model = m.name"]);
    }

    #[test]
    fn an_index_condition_on_the_first_column_narrows_whatever_its_operator() {
        let mut catalog = catalog();
        catalog.index_leading.insert(("public".into(), "calls_body_gin".into()), "body".into());
        let plan = json!([{"Plan": {"Node Type": "Bitmap Heap Scan", "Relation Name": "calls", "Schema": "public", "Alias": "calls", "Recheck Cond": "(calls.body ? $1)", "Filter": "(calls.deleted_at > $2)", "Plans": [{"Node Type": "Bitmap Index Scan", "Index Name": "calls_body_gin", "Index Cond": "(calls.body ? $1)"}]}}]);
        assert_eq!(postgres(&plan, &placeholders(&["k", "t"]), &catalog), []);
    }

    #[test]
    fn a_comparison_is_bare_through_casts_and_parentheses_and_not_inside_a_function() {
        let c = |text: &str| compared(&pg_tokens(text)).into_iter().map(|c| (c.alias.unwrap_or_default(), c.column, c.bare)).collect::<Vec<_>>();
        assert_eq!(c("((calls.status)::text = $1)"), [("calls".into(), "status".into(), true)]);
        assert_eq!(c("(lower(m.name) = $1)"), [("m".into(), "name".into(), false)]);
        assert_eq!(c("((c.a = $1) OR (\"Odd\".\"B\" = 'x'::text))"), [("c".into(), "a".into(), true), ("Odd".into(), "B".into(), true)]);
        assert_eq!(c("(c.id = ANY ($1))"), [("c".into(), "id".into(), true)]);
        assert_eq!(c("(c.status <> $1)"), []);
        assert_eq!(c("(c.model = m.name)"), [("c".into(), "model".into(), true), ("m".into(), "name".into(), true)]);
    }

    #[test]
    fn a_condition_keeps_parentheses_that_are_its_own_and_strings_as_written() {
        let p = placeholders(&["a", "b"]);
        assert_eq!(written("((workspace_id = $1) OR (status = $2))", &p), "(workspace_id = :a) OR (status = :b)");
        assert_eq!(written("(a = $1) OR (b = $2)", &p), "(a = :a) OR (b = :b)");
        assert_eq!(written("(x = '$1')", &p), "x = '$1'");
        assert_eq!(strip_prefix_words("(calls.a = c.calls.b)", "calls."), "(a = c.calls.b)");
    }

    fn op(addr: i64, opcode: &str, p1: i64, p2: i64, p3: i64) -> Op {
        Op { addr, opcode: opcode.into(), p1, p2, p3 }
    }

    fn sample(leading: &[(&str, &[&str])]) -> SqliteCatalog {
        let cols = |c: &[&str]| c.iter().map(|s| s.to_string()).collect();
        SqliteCatalog {
            roots: [((0, 2), Btree { table: "workspaces".into(), columns: cols(&["id", "name"]), index: false }), ((0, 4), Btree { table: "models".into(), columns: cols(&["name", "provider"]), index: false }), ((0, 5), Btree { table: "calls".into(), columns: cols(&["id", "workspace_id", "model", "status", "at"]), index: false })].into_iter().collect(),
            leading: leading.iter().map(|(t, c)| (t.to_string(), cols(c))).collect(),
        }
    }

    #[test]
    fn a_sqlite_loop_that_skips_rows_on_a_test_is_a_filter_unless_an_index_starts_with_its_column() {
        // `select id from calls where status = ?1`, on SQLite 3.54, and `delete from calls where status = ?1`.
        for open in ["OpenRead", "OpenWrite"] {
            let ops = [op(1, open, 0, 5, 0), op(2, "Rewind", 0, 8, 0), op(3, "Column", 0, 3, 1), op(4, "Ne", 2, 7, 1), op(5, "Rowid", 0, 3, 0), op(6, "ResultRow", 3, 1, 0), op(7, "Next", 0, 3, 0)];
            let scans = sqlite(&ops, &[], &sample(&[]));
            assert_eq!(scans.iter().map(|s| s.message("SQLite")).collect::<Vec<_>>(), ["SQLite reads every row of calls: no index serves its filter on status"], "{open}");
            assert_eq!(sqlite(&ops, &[], &sample(&[("calls", &["status"])])), [], "{open}");
        }
    }

    #[test]
    fn a_sqlite_test_on_another_tables_column_is_a_join_and_a_plain_loop_or_a_null_test_is_nothing() {
        // `select w.name, c.id from workspaces w join calls c on c.model = w.name where w.id = ?1`.
        let ops = [op(1, "OpenRead", 0, 2, 0), op(2, "OpenRead", 1, 5, 0), op(4, "SeekRowid", 0, 13, 1), op(5, "Rewind", 1, 13, 0), op(6, "Column", 1, 2, 2), op(7, "Column", 0, 1, 3), op(8, "Ne", 3, 12, 2), op(9, "Column", 0, 1, 4), op(10, "Rowid", 1, 5, 0), op(11, "ResultRow", 4, 2, 0), op(12, "Next", 1, 6, 0)];
        assert_eq!(sqlite(&ops, &[], &sample(&[]))[0].message("SQLite"), "SQLite reads every row of calls: no index serves its join on model");
        // `select id, name from workspaces`.
        let ops = [op(1, "OpenRead", 0, 2, 0), op(2, "Rewind", 0, 7, 0), op(3, "Rowid", 0, 1, 0), op(4, "Column", 0, 1, 2), op(5, "ResultRow", 1, 2, 0), op(6, "Next", 0, 3, 0)];
        assert_eq!(sqlite(&ops, &[], &sample(&[])), []);
        // `select c.id, m.provider from calls c join models m on m.name = c.model`: a null test before the lookup.
        let ops = [op(1, "OpenRead", 0, 5, 0), op(2, "OpenRead", 1, 4, 0), op(4, "Rewind", 0, 13, 0), op(5, "Column", 0, 2, 1), op(6, "IsNull", 1, 12, 0), op(7, "SeekGE", 1, 12, 1), op(10, "ResultRow", 2, 2, 0), op(12, "Next", 0, 5, 0)];
        assert_eq!(sqlite(&ops, &[], &sample(&[("models", &["name"])])), []);
        // `select id from calls where model <> ?1`: an Eq that skips the equal rows, which no index serves.
        let ops = [op(1, "OpenRead", 0, 5, 0), op(2, "Rewind", 0, 8, 0), op(3, "Column", 0, 2, 1), op(4, "Eq", 2, 7, 1), op(5, "Rowid", 0, 3, 0), op(6, "ResultRow", 3, 1, 0), op(7, "Next", 0, 3, 0)];
        assert_eq!(sqlite(&ops, &[], &sample(&[])), []);
        // `select id from calls where at < created`: two columns of one row.
        let ops = [op(1, "OpenRead", 0, 5, 0), op(2, "Rewind", 0, 9, 0), op(3, "Column", 0, 4, 1), op(4, "Column", 0, 1, 2), op(5, "Ge", 2, 8, 1), op(6, "Rowid", 0, 3, 0), op(7, "ResultRow", 3, 1, 0), op(8, "Next", 0, 3, 0)];
        assert_eq!(sqlite(&ops, &[], &sample(&[])), []);
    }

    #[test]
    fn a_sqlite_or_needs_an_index_on_each_branch_and_is_null_is_a_filter() {
        // `select id from calls where workspace_id = ?1 or status = ?2`: the first branch jumps into the body.
        let ops = [op(1, "OpenRead", 0, 5, 0), op(2, "Rewind", 0, 11, 0), op(3, "Column", 0, 1, 1), op(4, "Eq", 2, 8, 1), op(5, "Column", 0, 3, 3), op(6, "Ne", 4, 10, 3), op(8, "Rowid", 0, 5, 0), op(9, "ResultRow", 5, 1, 0), op(10, "Next", 0, 3, 0)];
        assert_eq!(sqlite(&ops, &[], &sample(&[("calls", &["workspace_id"])]))[0].columns, ["status", "workspace_id"]);
        assert_eq!(sqlite(&ops, &[], &sample(&[("calls", &["workspace_id", "status"])])), []);
        // `select id from calls where (workspace_id = ?1 or model = ?2) and status = ?3`, an index on status.
        let ops = [op(1, "OpenRead", 0, 5, 0), op(2, "Rewind", 0, 13, 0), op(3, "Column", 0, 1, 1), op(4, "Eq", 2, 7, 1), op(5, "Column", 0, 2, 3), op(6, "Ne", 4, 12, 3), op(7, "Column", 0, 3, 5), op(8, "Ne", 6, 12, 5), op(9, "Rowid", 0, 7, 0), op(10, "ResultRow", 7, 1, 0), op(12, "Next", 0, 3, 0)];
        assert_eq!(sqlite(&ops, &[], &sample(&[("calls", &["status"])])), []);
        assert_eq!(sqlite(&ops, &[], &sample(&[("calls", &["workspace_id"])])).len(), 1);
        // `… where (workspace_id <> ?1 or model = ?2) and status = ?3`, an index on model alone: its arm is optional.
        let ops = [op(1, "OpenRead", 0, 5, 0), op(2, "Rewind", 0, 13, 0), op(3, "Column", 0, 1, 1), op(4, "Ne", 2, 7, 1), op(5, "Column", 0, 2, 3), op(6, "Ne", 4, 12, 3), op(7, "Column", 0, 3, 5), op(8, "Ne", 6, 12, 5), op(9, "Rowid", 0, 7, 0), op(10, "ResultRow", 7, 1, 0), op(12, "Next", 0, 3, 0)];
        assert_eq!(sqlite(&ops, &[], &sample(&[("calls", &["model"])])).len(), 1);
        // `… where (workspace_id <> ?1 or model = ?2) and (status = ?3 or at = ?4)`, an index on model alone: the second OR is unserved.
        let ops = [op(1, "OpenRead", 0, 5, 0), op(2, "Rewind", 0, 15, 0), op(3, "Column", 0, 1, 1), op(4, "Ne", 2, 7, 1), op(5, "Column", 0, 2, 3), op(6, "Ne", 4, 14, 3), op(7, "Column", 0, 3, 5), op(8, "Eq", 6, 11, 5), op(9, "Column", 0, 4, 7), op(10, "Ne", 8, 14, 7), op(11, "Rowid", 0, 9, 0), op(12, "ResultRow", 9, 1, 0), op(14, "Next", 0, 3, 0)];
        assert_eq!(sqlite(&ops, &[], &sample(&[("calls", &["model"])])).len(), 1);
        assert_eq!(sqlite(&ops, &[], &sample(&[("calls", &["status", "at"])])), []);
        // `… where (workspace_id <> ?1 or model = ?2) and (status = ?3 or at < id)`: the second OR has an arm no index serves.
        let ops = [op(1, "OpenRead", 0, 5, 0), op(2, "Rewind", 0, 16, 0), op(3, "Column", 0, 1, 1), op(4, "Ne", 2, 7, 1), op(5, "Column", 0, 2, 3), op(6, "Ne", 4, 15, 3), op(7, "Column", 0, 3, 5), op(8, "Eq", 6, 12, 5), op(9, "Column", 0, 4, 7), op(10, "Column", 0, 0, 8), op(11, "Ge", 8, 15, 7), op(12, "Rowid", 0, 9, 0), op(13, "ResultRow", 9, 1, 0), op(15, "Next", 0, 3, 0)];
        assert_eq!(sqlite(&ops, &[], &sample(&[("calls", &["model"])])), []);
        // Without the AND's term, `… where workspace_id <> ?1 or model = ?2`: an OR no index serves.
        let ops = [op(1, "OpenRead", 0, 5, 0), op(2, "Rewind", 0, 11, 0), op(3, "Column", 0, 1, 1), op(4, "Ne", 2, 7, 1), op(5, "Column", 0, 2, 3), op(6, "Ne", 4, 10, 3), op(7, "Rowid", 0, 7, 0), op(8, "ResultRow", 7, 1, 0), op(10, "Next", 0, 3, 0)];
        assert_eq!(sqlite(&ops, &[], &sample(&[])), []);
        // `select c.id from calls p cross join calls c on c.at > p.at where p.id = ?1`: a self-join is two rows.
        let ops = [op(1, "OpenRead", 0, 5, 0), op(2, "OpenRead", 1, 5, 0), op(3, "SeekRowid", 0, 12, 1), op(4, "Rewind", 1, 12, 0), op(5, "Column", 1, 4, 2), op(6, "Column", 0, 4, 3), op(7, "Le", 3, 11, 2), op(8, "Rowid", 1, 4, 0), op(9, "ResultRow", 4, 1, 0), op(11, "Next", 1, 5, 0)];
        assert_eq!(sqlite(&ops, &[], &sample(&[]))[0].message("SQLite"), "SQLite reads every row of calls: no index serves its join on at");
        // `select id from calls where status is null`.
        let ops = [op(1, "OpenRead", 0, 5, 0), op(2, "Rewind", 0, 7, 0), op(3, "Column", 0, 3, 1), op(4, "NotNull", 1, 6, 0), op(5, "ResultRow", 1, 1, 0), op(6, "Next", 0, 3, 0)];
        assert_eq!(sqlite(&ops, &[], &sample(&[]))[0].message("SQLite"), "SQLite reads every row of calls: no index serves its filter on status");
    }

    #[test]
    fn a_sqlite_automatic_index_is_a_join_on_its_own_table_and_columns() {
        // `select c.id, m.provider from calls c join models m on m.name = c.model`, models unindexed: SQLite indexes models as it joins.
        let ops = [op(1, "OpenRead", 0, 5, 0), op(2, "OpenRead", 1, 4, 0), op(3, "Rewind", 0, 20, 0), op(4, "Once", 0, 12, 0), op(5, "OpenAutoindex", 2, 3, 0), op(6, "Rewind", 1, 12, 0), op(7, "Column", 1, 0, 1), op(8, "Column", 1, 1, 2), op(9, "MakeRecord", 1, 3, 4), op(10, "IdxInsert", 2, 4, 0), op(11, "Next", 1, 7, 0), op(13, "SeekGE", 2, 19, 5), op(18, "ResultRow", 6, 2, 0), op(19, "Next", 0, 4, 0)];
        let automatic = sqlite_automatic(&["SCAN c".into(), "SEARCH m USING AUTOMATIC COVERING INDEX (name=?)".into()]);
        assert_eq!(sqlite(&ops, &automatic, &sample(&[])).iter().map(|s| s.message("SQLite")).collect::<Vec<_>>(), ["SQLite reads every row of models: no index serves its join on name"]);
    }

    #[test]
    fn a_mysql_full_scan_is_reported_unless_an_index_starts_with_the_condition_and_an_implied_null_test_is_none() {
        let tables: HashMap<String, (String, String)> = [("m", "models"), ("c", "calls"), ("calls", "calls"), ("models", "models")].into_iter().map(|(a, t)| (a.into(), ("sample".into(), t.into()))).collect();
        let leading: HashMap<(String, String), HashMap<String, String>> = [("models", vec![("PRIMARY", "name")]), ("calls", vec![("PRIMARY", "id"), ("workspace_id", "workspace_id")])].into_iter().map(|(t, ks)| (("sample".to_string(), t.to_string()), ks.into_iter().map(|(k, c)| (k.to_string(), c.to_string())).collect())).collect();
        let plan = json!({"query_block": {"nested_loop": [
            {"table": {"table_name": "m", "access_type": "ALL", "possible_keys": ["PRIMARY"], "attached_condition": "(`sample`.`m`.`provider` = 'a')"}},
            {"table": {"table_name": "c", "access_type": "ALL", "attached_condition": "(`sample`.`c`.`model` = `sample`.`m`.`name`)"}}
        ]}});
        assert_eq!(mysql(&plan, &tables, &leading).scans.iter().map(|s| s.message("MySQL")).collect::<Vec<_>>(), ["MySQL reads every row of models: no index serves its filter on provider", "MySQL reads every row of calls: no index serves its join on model"]);
        let served = json!({"query_block": {"table": {"table_name": "calls", "access_type": "index", "possible_keys": ["workspace_id"], "attached_condition": "(`sample`.`calls`.`workspace_id` > 'a')"}}});
        assert_eq!(mysql(&served, &tables, &leading), Planned::default());
        let implied = json!({"query_block": {"table": {"table_name": "c", "access_type": "ALL", "attached_condition": "(`sample`.`c`.`model` is not null)"}}});
        assert_eq!(mysql(&implied, &tables, &leading), Planned::default());
        let quoted = json!({"query_block": {"table": {"table_name": "calls", "access_type": "ALL", "attached_condition": "(`sample`.`calls`.`status` = '`x`.`y`')"}}});
        assert_eq!(mysql(&quoted, &tables, &leading).scans[0].columns, ["status"]);
        // An OR one of whose branches no index serves, and a comparison no index serves.
        let or = json!({"query_block": {"table": {"table_name": "calls", "access_type": "ALL", "attached_condition": "((`sample`.`calls`.`workspace_id` = 1) or (`sample`.`calls`.`status` = 'a'))"}}});
        assert_eq!(mysql(&or, &tables, &leading).scans[0].columns, ["workspace_id", "status"]);
        for condition in ["(`sample`.`calls`.`status` <> 'a')", "(lower(`sample`.`calls`.`status`) like 'a%')", "(`sample`.`calls`.`at` < `sample`.`calls`.`created`)", "((`sample`.`calls`.`status` = 'l''été') and (`sample`.`calls`.`id` = 1))"] {
            let plan = json!({"query_block": {"table": {"table_name": "calls", "access_type": "ALL", "attached_condition": condition}}});
            assert_eq!(mysql(&plan, &tables, &leading), Planned::default(), "{condition}");
        }
        let null = json!({"query_block": {"table": {"table_name": "calls", "access_type": "ALL", "attached_condition": "(`sample`.`calls`.`deleted_at` is null)"}}});
        assert_eq!(mysql(&null, &tables, &leading).scans[0].columns, ["deleted_at"]);
        // A table of another database is held to that database's indexes, which here are none.
        let mut elsewhere = tables.clone();
        elsewhere.insert("calls".into(), ("archive".into(), "calls".into()));
        let served = json!({"query_block": {"table": {"table_name": "calls", "access_type": "ALL", "attached_condition": "(`archive`.`calls`.`workspace_id` = 1)"}}});
        assert_eq!(mysql(&served, &elsewhere, &leading).scans.len(), 1);
        assert_eq!(mysql_split("((`t`.`a` = 'l''été or x') or (`t`.`b` = 1))", " or "), ["(`t`.`a` = 'l''été or x')", "(`t`.`b` = 1)"]);
        // An OR nested in an AND needs an index on each of its branches.
        let nested = json!({"query_block": {"table": {"table_name": "calls", "access_type": "ALL", "attached_condition": "(((`sample`.`calls`.`workspace_id` = 1) or (`sample`.`calls`.`status` = 'a')) and (`sample`.`calls`.`at` > '2000-01-01'))"}}});
        assert_eq!(mysql(&nested, &tables, &leading).scans.len(), 1);
        let cut = json!({"query_block": {"select_id": 1, "message": "no matching row in const table"}});
        assert!(mysql(&cut, &tables, &leading).unchecked.is_some());
    }

    #[test]
    fn mysqls_rewritten_statement_names_each_alias() {
        let aliases = mysql_aliases("/* select#1 */ select `m`.`provider` AS `provider`,count(0) AS `count(*)` from `sample`.`models` `m` join `archive`.`calls` `c` where ((`c`.`model` = `m`.`name`) and (`m`.`provider` = '0')) group by `m`.`provider`");
        assert_eq!(aliases.get("m"), Some(&("sample".to_string(), "models".to_string())));
        assert_eq!(aliases.get("c"), Some(&("archive".to_string(), "calls".to_string())));
        let group = mysql_aliases("/* select#1 */ select `c`.`id` AS `id` from `sample`.`calls` `c` left join (`sample`.`peers` `p` join `sample`.`tailtab` `t`) on(((`t`.`id` = `p`.`id`) and (`p`.`label` = 'active'))) where true");
        assert_eq!(group.get("p"), Some(&("sample".to_string(), "peers".to_string())));
        let bare = mysql_aliases("/* select#1 */ select `sample`.`calls`.`id` AS `id` from `sample`.`calls` where (`sample`.`calls`.`status` = '0')");
        assert_eq!(bare.len(), 1);
        assert_eq!(bare.get("calls"), Some(&("sample".to_string(), "calls".to_string())));
    }
}
