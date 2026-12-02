//! The rows that break a SQLite database's foreign keys, counted from each key's declaration, as a
//! deploy holds them on Turso's engine, whose `pragma foreign_key_check` answers with no rows before
//! 0.9: on the command line's host of that engine and on an app's own connection to it alike.
use crate::Error;

/// A name as SQLite writes it quoted.
pub(crate) fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// The rows of every table that break one of its foreign keys, as `pragma foreign_key_check`
/// counts them, read from each key's declaration: a row whose key columns are all set and that no
/// parent row matches, compared as a key compares, by the parent column's affinity and collation.
/// As Turso's engine does, it fails on a key whose parent columns aren't the parent's primary key or
/// a unique index on them, in their order, or whose parent is a view. Turso's engine answers the
/// pragma with no rows before 0.9, so a database on it is held this way.
pub async fn broken_keys(db: &mut crate::db::Db) -> Result<usize, Error> {
    // The same columns in the same order: Turso's engine refuses a key whose columns are the parent
    // key's in another order, which SQLite takes.
    let same = |a: &[String], b: &[String]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.eq_ignore_ascii_case(y));
    let mut broken = 0;
    for table in db.rows("select name from sqlite_schema where type = 'table' and name not like 'sqlite!_%' escape '!'").await? {
        let name = table.text("name").to_string();
        let mut keys: std::collections::BTreeMap<i64, Vec<(i64, String, String, Option<String>)>> = Default::default();
        for c in db.rows(&format!("pragma foreign_key_list({})", quoted(&name))).await? {
            let number = |k: &str| c.get(k).and_then(|v| v.parse::<i64>().ok()).unwrap_or_default();
            keys.entry(number("id")).or_default().push((number("seq"), c.text("table").to_string(), c.text("from").to_string(), c.get("to").filter(|t| !t.is_empty()).map(String::from)));
        }
        for key in keys.values_mut() {
            key.sort_by_key(|k| k.0);
            let parent = key[0].1.clone();
            let mismatch = || Error::new(format!("foreign key mismatch - {} referencing {}", quoted(&name), quoted(&parent)));
            let set = key.iter().map(|k| format!("c.{} is not null", quoted(&k.2))).collect::<Vec<_>>().join(" and ");
            let kind = db.rows(&format!("select type from sqlite_schema where type in ('table', 'view') and name = {} collate nocase", crate::db::literal(&parent))).await?;
            let mut unmatched = String::new();
            match kind.first().map(|r| r.text("type").to_string()).as_deref() {
                Some("view") => return Err(mismatch()),
                // A parent table that doesn't exist matches no row.
                None => {}
                Some(_) => {
                    let mut pk: Vec<(i64, String)> = db.rows(&format!("pragma table_info({})", quoted(&parent))).await?.iter().filter_map(|c| c.get("pk").and_then(|p| p.parse::<i64>().ok()).filter(|p| *p > 0).map(|p| (p, c.text("name").to_string()))).collect();
                    pk.sort();
                    let primary: Vec<String> = pk.into_iter().map(|(_, n)| n).collect();
                    // A key that names no columns takes the parent's primary key.
                    let to: Vec<String> = if key.iter().all(|k| k.3.is_some()) { key.iter().map(|k| k.3.clone().unwrap_or_default()).collect() } else { primary.clone() };
                    let mut unique = same(&to, &primary);
                    if !unique {
                        for index in db.rows(&format!("pragma index_list({})", quoted(&parent))).await? {
                            if index.text("unique") == "1" && index.text("partial") != "1" {
                                let columns: Vec<String> = db.rows(&format!("pragma index_info({})", quoted(index.text("name")))).await?.iter().map(|c| c.text("name").to_string()).collect();
                                unique |= same(&to, &columns);
                            }
                        }
                    }
                    if !unique || to.len() != key.len() {
                        return Err(mismatch());
                    }
                    // `+` takes the child's affinity off its value, so the parent column's affinity and collation decide the match.
                    let on = key.iter().zip(&to).map(|(k, t)| format!("p.{} = +c.{}", quoted(t), quoted(&k.2))).collect::<Vec<_>>().join(" and ");
                    unmatched = format!(" and not exists (select 1 from {} as p where {on})", quoted(&parent));
                }
            }
            let count = db.rows(&format!("select count(*) as n from {} as c where {set}{unmatched}", quoted(&name))).await?;
            broken += count.first().and_then(|r| r.text("n").parse::<usize>().ok()).unwrap_or_default();
        }
    }
    Ok(broken)
}
