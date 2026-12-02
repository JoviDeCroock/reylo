//! Row comparisons by `=` and `<>` as the scalar comparisons Postgres's analysis makes of them.
//!
//! The server never compares two rows written field by field as rows: `(a, b) = (c, d)` is `a = c
//! AND b = d`, and `(a, b) <> (c, d)` is `a <> c OR b <> d`, each pair's operator resolved as it
//! would be written alone (`make_row_comparison_op`); `(a, b) IN ((1, 2), (3, 4))` is those
//! comparisons joined by `OR`, and `NOT IN` by `AND` (`transformAExprIn`). The parse is read in
//! that shape, once, where every parse of the engine is made ([`crate::stack::parse`]), so that
//! every rule that reads an equality (a key a filter or a join matches, a column a test is strict
//! in, a join a WHERE reduces) reads it written either way. A row whose field is a row itself is
//! compared with the record type's operator, and one that expands a `*` has as many fields as the
//! relation has columns; neither is rewritten.

use syntax::postgres::generated_names::c::{AEXPR_OP, AND_EXPR, OR_EXPR};
use syntax::postgres::generated_names::{f, t};
use syntax::postgres::nodes::V;

/// `AEXPR_IN` of `A_Expr_Kind`, as the grammar's values number it: the grammar's actions write
/// no such node themselves, so the generated names leave it out.
const AEXPR_IN: i64 = 6;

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
        AEXPR_OP => compared(&operator, &fields, &right, &location),
        // An IN list of rows: one comparison per row, any of them true (`<>`: all of them).
        AEXPR_IN if right.is_a(t::T_List) => {
            let rows = right.items().iter().map(|row| compared(&operator, &fields, row, &location)).collect::<Option<Vec<V>>>()?;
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

/// `left` compared with the row `right` by `operator`, pair by pair: the pairs' comparisons joined
/// by `AND` for `=` and by `OR` for `<>`, and one pair's comparison alone. `None` where `right`
/// is no row of as many fields.
fn compared(operator: &str, left: &[V], right: &V, location: &V) -> Option<V> {
    let right = fields(right).filter(|r| r.len() == left.len())?;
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
    Some(joined(if operator == "=" { AND_EXPR } else { OR_EXPR }, pairs, location))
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
    fn a_comparison_postgres_reads_otherwise_is_left_as_written() {
        // Ordering comparisons are a row comparison of their own (`RowCompareExpr`).
        for sql in [
            "SELECT 1 FROM t WHERE (a, b) < (1, 2)",
            // A field that is a row is compared with the record type's `=`.
            "SELECT 1 FROM t WHERE ((a, b), c) = ((1, 2), 3)",
            // A `*` expands to every column.
            "SELECT 1 FROM t WHERE ROW(t.*) = ROW(u.*)",
            // A subquery compares its rows.
            "SELECT 1 FROM t WHERE (a, b) = (SELECT 1, 2)",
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
