//! Row comparisons by `=` and `<>` as the scalar comparisons Postgres's analysis makes of them.
//!
//! The server never compares two rows written field by field as rows: `(a, b) = (c, d)` is `a = c
//! AND b = d`, and `(a, b) <> (c, d)` is `a <> c OR b <> d`, each pair's operator resolved as it
//! would be written alone (`make_row_comparison_op`); `(a, b) IN ((1, 2), (3, 4))` is those
//! comparisons joined by `OR`, and `NOT IN` by `AND` (`transformAExprIn`). The parse is read in
//! that shape, once, where every parse of the engine is made ([`crate::stack::parse`]), so that
//! every rule that reads an equality (a key a filter or a join matches, a column a test is strict
//! in, a join a WHERE reduces) reads it written either way. A row compared with a subquery's one
//! row, `(a, b) = (SELECT x, y …)`, is read the same way, each field against that field of the
//! row, `a = (SELECT f1 FROM (SELECT x, y …) AS r(f1, f2)) AND …`: the server compares the row it
//! finds, so a row passes only where each field equals its own. A row whose field is a row itself
//! is compared with the record type's operator, and one that expands a `*` has as many fields as
//! the relation has columns; neither is rewritten.

use syntax::postgres::generated_names::c::{AEXPR_OP, AND_EXPR, OR_EXPR};
use syntax::postgres::generated_names::{f, t};
use syntax::postgres::nodes::V;

/// `AEXPR_IN` of `A_Expr_Kind` and `EXPR_SUBLINK` of `SubLinkType`, as the grammar's values
/// number them, which the generated names leave out.
const AEXPR_IN: i64 = 6;
const EXPR_SUBLINK: i64 = 4;
/// The names a subquery's row is projected by, which no statement reads.
const ROW: &str = "reylo_row";

/// Rewrite every row comparison under `list`, the grammar's list of statements, in place.
pub fn expand(list: &V) {
    // A walk with a stack of its own: a statement may nest deeper than the thread's stack.
    let mut pending = vec![list.clone()];
    while let Some(value) = pending.pop() {
        match &value {
            V::Node(node) => {
                for (field, child) in node.fields() {
                    match expanded(&child) {
                        Some(new) => {
                            node.set(field, new.clone());
                            pending.push(new);
                        }
                        None => pending.push(child),
                    }
                }
            }
            V::List(items) => {
                let count = items.borrow().len();
                for at in 0..count {
                    let child = items.borrow()[at].clone();
                    match expanded(&child) {
                        Some(new) => {
                            items.borrow_mut()[at] = new.clone();
                            pending.push(new);
                        }
                        None => pending.push(child),
                    }
                }
            }
            _ => {}
        }
    }
}

/// The scalar comparisons a row comparison is, where `value` is one.
fn expanded(value: &V) -> Option<V> {
    if !value.is_a(t::T_A_Expr) {
        return None;
    }
    let operator = operator(value)?;
    let (left, right, location) = (value.get(f::F_lexpr), value.get(f::F_rexpr), value.get(f::F_location));
    let fields = fields(&left)?;
    match value.get(f::F_kind).int() {
        AEXPR_OP => Some(compared(&operator, &fields, row(&right, fields.len()).or_else(|| projected(&right, fields.len()))?, &location)),
        // An IN list of rows: one comparison per row, any of them true (`<>`: all of them).
        // Each row's comparison has its own copy of the left fields.
        AEXPR_IN if right.is_a(t::T_List) && (right.len() < 2 || !fields.iter().any(holds_copier)) => {
            let rows = right.items().iter().map(|r| Some(compared(&operator, &fields, row(r, fields.len())?, &location))).collect::<Option<Vec<V>>>()?;
            Some(joined(if operator == "=" { OR_EXPR } else { AND_EXPR }, rows, &location))
        }
        _ => None,
    }
}

/// `=` or `<>`, written alone (a schema-qualified operator is left as it is written).
fn operator(value: &V) -> Option<String> {
    let name = value.get(f::F_name).items();
    let [only] = name.as_slice() else { return None };
    let operator = only.is_a(t::T_String).then(|| only.get(f::F_sval)).and_then(|s| match s {
        V::Str(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
        _ => None,
    })?;
    ["=", "<>"].contains(&operator.as_str()).then_some(operator)
}

/// The fields of a row written field by field, `(a, b)` or `ROW(a, b)`: none of them a row or a `*`.
fn fields(value: &V) -> Option<Vec<V>> {
    if !value.is_a(t::T_RowExpr) {
        return None;
    }
    let fields = value.get(f::F_args).items();
    let plain = |field: &V| {
        let star = |names: V| names.items().last().is_some_and(|n| n.is_a(t::T_A_Star));
        !field.is_a(t::T_RowExpr) && !(field.is_a(t::T_ColumnRef) && star(field.get(f::F_fields))) && !(field.is_a(t::T_A_Indirection) && star(field.get(f::F_indirection)))
    };
    (!fields.is_empty() && fields.iter().all(plain)).then_some(fields)
}

/// The fields of `value` where it is a row of `count` fields written field by field.
fn row(value: &V, count: usize) -> Option<Vec<V>> {
    fields(value).filter(|r| r.len() == count)
}

/// Each of the `count` fields of the one row a scalar subquery returns, as a subquery of its own:
/// `(SELECT reylo_row.f2 FROM (<the subquery>) AS reylo_row(f1, f2))` for the second.
/// Each field has its own copy of the subquery.
fn projected(value: &V, count: usize) -> Option<Vec<V>> {
    if !value.is_a(t::T_SubLink) || value.get(f::F_subLinkType).int() != EXPR_SUBLINK || !value.get(f::F_subselect).is_a(t::T_SelectStmt) || holds_copier(&value.get(f::F_subselect)) {
        return None;
    }
    let string = |text: &str| {
        let s = V::node(t::T_String);
        s.set(f::F_sval, V::s(text));
        s
    };
    let location = value.get(f::F_location);
    Some(
        (1..=count)
            .map(|at| {
                let alias = V::node(t::T_Alias);
                alias.set(f::F_aliasname, V::s(ROW));
                alias.set(f::F_colnames, V::list((1..=count).map(|i| string(&format!("f{i}"))).collect()));
                let from = V::node(t::T_RangeSubselect);
                from.set(f::F_lateral, V::Int(0));
                from.set(f::F_subquery, value.get(f::F_subselect).copied());
                from.set(f::F_alias, alias);
                let column = V::node(t::T_ColumnRef);
                column.set(f::F_fields, V::list(vec![string(ROW), string(&format!("f{at}"))]));
                column.set(f::F_location, location.clone());
                let target = V::node(t::T_ResTarget);
                target.set(f::F_val, column);
                target.set(f::F_location, location.clone());
                let select = V::node(t::T_SelectStmt);
                select.set(f::F_targetList, V::list(vec![target]));
                select.set(f::F_fromClause, V::list(vec![from]));
                let link = V::node(t::T_SubLink);
                link.set(f::F_subLinkType, V::Int(EXPR_SUBLINK));
                link.set(f::F_subselect, select);
                link.set(f::F_location, location.clone());
                link
            })
            .collect(),
    )
}

/// Whether `value` holds anywhere a comparison whose reading copies part of it: a row compared
/// with a subquery, which copies the subquery once per field, and a row in an IN list of several,
/// which copies the row once per entry. A comparison that copies a part holding another is left
/// as written, so that copies never multiply however deeply they nest.
fn holds_copier(value: &V) -> bool {
    let mut pending = vec![value.clone()];
    while let Some(value) = pending.pop() {
        if value.is_a(t::T_A_Expr) && value.get(f::F_lexpr).is_a(t::T_RowExpr) {
            let right = value.get(f::F_rexpr);
            if right.is_a(t::T_SubLink) || (value.get(f::F_kind).int() == AEXPR_IN && right.len() > 1) {
                return true;
            }
        }
        match &value {
            V::Node(node) => pending.extend(node.fields().into_iter().map(|(_, child)| child)),
            V::List(items) => pending.extend(items.borrow().iter().cloned()),
            _ => {}
        }
    }
    false
}

/// `left` compared with `right`, pair by pair, by `operator`: the pairs' comparisons joined by
/// `AND` for `=` and by `OR` for `<>`, and one pair's comparison alone.
fn compared(operator: &str, left: &[V], right: Vec<V>, location: &V) -> V {
    let pairs: Vec<V> = left
        .iter()
        .zip(right)
        .map(|(l, r)| {
            let name = V::node(t::T_String);
            name.set(f::F_sval, V::s(operator));
            let pair = V::node(t::T_A_Expr);
            pair.set(f::F_kind, V::Int(AEXPR_OP));
            pair.set(f::F_name, V::list(vec![name]));
            pair.set(f::F_lexpr, l.copied());
            pair.set(f::F_rexpr, r);
            pair.set(f::F_location, location.clone());
            pair
        })
        .collect();
    joined(if operator == "=" { AND_EXPR } else { OR_EXPR }, pairs, location)
}

/// One comparison as it is, or several joined by a boolean operator.
fn joined(op: i64, mut args: Vec<V>, location: &V) -> V {
    if args.len() == 1 {
        return args.remove(0);
    }
    let node = V::node(t::T_BoolExpr);
    node.set(f::F_boolop, V::Int(op));
    node.set(f::F_args, V::list(args));
    node.set(f::F_location, location.clone());
    node
}

#[cfg(test)]
mod tests {
    use crate::stack;

    /// The statement's first WHERE (or select list), deparsed.
    fn read(sql: &str) -> String {
        stack::deparse(&stack::parse(sql).expect("the statement parses").protobuf).expect("the tree deparses")
    }

    #[test]
    fn a_row_comparison_is_the_scalar_comparisons_postgres_makes_of_it() {
        assert_eq!(read("SELECT 1 FROM t WHERE (a, b) = ($1, $2)"), "SELECT 1 FROM t WHERE a = $1 AND b = $2");
        assert_eq!(read("SELECT 1 FROM t WHERE ROW(a, b) = ROW(1, 2)"), "SELECT 1 FROM t WHERE a = 1 AND b = 2");
        assert_eq!(read("SELECT 1 FROM t WHERE (a, b) <> (1, 2)"), "SELECT 1 FROM t WHERE a <> 1 OR b <> 2");
        assert_eq!(read("SELECT 1 FROM t WHERE ROW(a) = ROW(1)"), "SELECT 1 FROM t WHERE a = 1");
        assert_eq!(read("SELECT 1 FROM t WHERE (a, b) IN ((1, 2), (3, 4))"), "SELECT 1 FROM t WHERE (a = 1 AND b = 2) OR (a = 3 AND b = 4)");
        assert_eq!(read("SELECT 1 FROM t WHERE (a, b) IN ((1, 2))"), "SELECT 1 FROM t WHERE a = 1 AND b = 2");
        assert_eq!(read("SELECT 1 FROM t WHERE (a, b) NOT IN ((1, 2), (3, 4))"), "SELECT 1 FROM t WHERE (a <> 1 OR b <> 2) AND (a <> 3 OR b <> 4)");
        // Anywhere in the statement: a join's condition, a select list, a subquery.
        assert_eq!(
            read("SELECT (x.a, x.b) = (1, 2) AS same FROM x JOIN y ON (x.a, x.b) = (y.a, y.b) WHERE EXISTS (SELECT 1 FROM z WHERE (z.a, z.b) = (x.a, x.b))"),
            "SELECT x.a = 1 AND x.b = 2 AS same FROM x JOIN y ON x.a = y.a AND x.b = y.b WHERE EXISTS (SELECT 1 FROM z WHERE z.a = x.a AND z.b = x.b)"
        );
    }

    #[test]
    fn a_row_compared_with_a_subquery_is_each_field_against_its_own() {
        assert_eq!(
            read("SELECT 1 FROM t WHERE (a, b) = (SELECT x, y FROM u ORDER BY 2 LIMIT 1)"),
            "SELECT 1 FROM t WHERE a = (SELECT reylo_row.f1 FROM (SELECT x, y FROM u ORDER BY 2 LIMIT 1) reylo_row(f1, f2)) AND b = (SELECT reylo_row.f2 FROM (SELECT x, y FROM u ORDER BY 2 LIMIT 1) reylo_row(f1, f2))"
        );
        assert_eq!(read("SELECT 1 FROM t WHERE ROW(a) <> (SELECT 1)"), "SELECT 1 FROM t WHERE a <> (SELECT reylo_row.f1 FROM (SELECT 1) reylo_row(f1))");
        // One whose subquery compares a row with a subquery in turn is left as written, and so is
        // an IN list of several rows whose row holds one, so that nesting never multiplies the
        // copies.
        let nested = "SELECT 1 FROM t WHERE (a, b) = (SELECT x, y FROM u WHERE (x, y) = (SELECT 1, 2))";
        assert_eq!(read(nested), syntax::postgres::parse_at_most(nested, stack::MAX_DEPTH as u32).unwrap().deparse(Default::default()).unwrap().replace("(x, y) = (SELECT 1, 2)", "x = (SELECT reylo_row.f1 FROM (SELECT 1, 2) reylo_row(f1, f2)) AND y = (SELECT reylo_row.f2 FROM (SELECT 1, 2) reylo_row(f1, f2))"));
        let listed = "SELECT 1 FROM t WHERE ((SELECT 1 WHERE (x, 0) IN ((1, 0), (2, 0))), 0) IN ((1, 0), (2, 0))";
        assert_eq!(read(listed), syntax::postgres::parse_at_most(listed, stack::MAX_DEPTH as u32).unwrap().deparse(Default::default()).unwrap().replace("(x, 0) IN ((1, 0), (2, 0))", "(x = 1 AND 0 = 0) OR (x = 2 AND 0 = 0)"));
    }

    #[test]
    fn a_comparison_postgres_reads_otherwise_is_left_as_written() {
        // Ordering comparisons are a row comparison of their own (`RowCompareExpr`).
        for sql in [
            "SELECT 1 FROM t WHERE (a, b) < (1, 2)",
            // A field that is a row is compared with the record type's `=`.
            "SELECT 1 FROM t WHERE ((a, b), c) = ((1, 2), 3)",
            // A `*` expands to every column.
            "SELECT 1 FROM t WHERE ROW(t.*) = ROW(u.*)",
            // A subquery of rows is a semi-join, never one row.
            "SELECT 1 FROM t WHERE (a, b) IN (SELECT x, y FROM u)",
            // An operator named with its schema, a row against a whole-row value, and rows of different widths, which the server refuses.
            "SELECT 1 FROM t WHERE (a, b) OPERATOR(pg_catalog.=) (1, 2)",
            "SELECT 1 FROM t WHERE (a, b) = r",
            "SELECT 1 FROM t WHERE (a, b) = (1, 2, 3)",
        ] {
            assert_eq!(read(sql), syntax::postgres::parse_at_most(sql, stack::MAX_DEPTH as u32).unwrap().deparse(Default::default()).unwrap(), "{sql}");
        }
    }
}
