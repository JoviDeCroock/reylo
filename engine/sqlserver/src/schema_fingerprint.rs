//! The schema's fingerprint: one query whose answer changes when anything an analysis reads
//! changes, so that an analysis kept by it (`reylo/.cache/`, which the type check and the build
//! steps share) is current while the answer is. Every host runs this one text (`reylo-engine`'s
//! `sqlserver` program, through its `schema` request).
//!
//! It holds the server's version, the database's compatibility level and collation and the
//! session's default schema, which decide what a statement may call, how its text compares and
//! where an unqualified name goes; and, for every column, index, module (view, function,
//! procedure, trigger), synonym and sequence of the database that the server did not ship itself,
//! a line: a column with its type, length, precision, scale, nullability, collation, identity,
//! whether it is hidden and its default; an index with its key columns in order in its one line,
//! whether each is included, and whether the index is unique, a primary key, filtered (by what) or
//! disabled, and whether it ignores duplicate keys; a module by a hash of its definition; a synonym by what it
//! names; a sequence by its type. A name the server made up (an unnamed key's) is left out, and the
//! lines are hashed in their order, so that a database built by the same migrations has the same
//! fingerprint. The catalog's columns are of several collations, each text read in the database's own.

/// The query. Its one row is the server's version, the database's settings and a SHA-256 of every line.
pub const QUERY: &str = "select concat(@@version, ' ', (select compatibility_level from sys.databases where name = db_name()), ' ', convert(nvarchar(128), databasepropertyex(db_name(), 'Collation')) collate database_default, ' ', schema_name() collate database_default, ' ', convert(varchar(64), hashbytes('SHA2_256', string_agg(cast(x as nvarchar(max)), nchar(10)) within group (order by x)), 2)) as fingerprint from (
    select concat_ws(' ', 'c', object_schema_name(c.object_id) collate database_default, object_name(c.object_id) collate database_default, c.column_id, c.name collate database_default, type_name(c.user_type_id) collate database_default, c.max_length, c.precision, c.scale, c.is_nullable, c.collation_name collate database_default, c.is_identity, c.is_computed, c.is_hidden, d.definition collate database_default) as x from sys.columns c join sys.objects o on o.object_id = c.object_id left join sys.default_constraints d on d.object_id = c.default_object_id where o.is_ms_shipped = 0
    union all select concat_ws(' ', 'i', object_schema_name(i.object_id) collate database_default, object_name(i.object_id) collate database_default, case when k.is_system_named = 1 then '' else i.name collate database_default end, i.is_unique, i.is_primary_key, i.filter_definition collate database_default, i.is_disabled, i.ignore_dup_key, (select string_agg(cast(concat_ws(':', col_name(ic.object_id, ic.column_id) collate database_default, ic.key_ordinal, ic.is_included_column) as nvarchar(max)), ',') within group (order by ic.key_ordinal, ic.index_column_id) from sys.index_columns ic where ic.object_id = i.object_id and ic.index_id = i.index_id)) from sys.indexes i join sys.objects o on o.object_id = i.object_id left join sys.key_constraints k on k.parent_object_id = i.object_id and k.unique_index_id = i.index_id where o.is_ms_shipped = 0 and i.type > 0
    union all select concat_ws(' ', 'm', object_schema_name(m.object_id) collate database_default, object_name(m.object_id) collate database_default, convert(varchar(64), hashbytes('SHA2_256', m.definition), 2)) from sys.sql_modules m join sys.objects o on o.object_id = m.object_id where o.is_ms_shipped = 0
    union all select concat_ws(' ', 's', schema_name(s.schema_id) collate database_default, s.name collate database_default, s.base_object_name collate database_default) from sys.synonyms s
    union all select concat_ws(' ', 'q', schema_name(q.schema_id) collate database_default, q.name collate database_default, type_name(q.user_type_id) collate database_default) from sys.sequences q
  ) t";

#[cfg(test)]
mod tests {
    /// Every catalog view and database property the engine reads is one the fingerprint reads, so
    /// that a change to it moves the fingerprint.
    #[test]
    fn the_fingerprint_reads_what_the_engine_reads() {
        // The describe procedures read the catalog the lines above cover.
        let described = ["sys.dm_exec_describe_first_result_set", "sys.sp_describe_undeclared_parameters"];
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for entry in std::fs::read_dir(&root).unwrap().flatten() {
            if entry.file_name() == "schema_fingerprint.rs" {
                continue;
            }
            let source = std::fs::read_to_string(entry.path()).unwrap();
            for (i, _) in source.match_indices("sys.") {
                let name: String = format!("sys.{}", source[i + 4..].chars().take_while(|c| c.is_ascii_lowercase() || *c == '_').collect::<String>());
                if !described.contains(&name.as_str()) {
                    assert!(super::QUERY.contains(&name), "{}: the engine reads {name}, which the fingerprint doesn't", entry.file_name().to_string_lossy());
                }
            }
            for (i, _) in source.match_indices("databasepropertyex(db_name(), '") {
                let property: String = source[i + "databasepropertyex(db_name(), '".len()..].chars().take_while(|c| *c != '\'').collect();
                assert!(super::QUERY.contains(&format!("databasepropertyex(db_name(), '{property}')")), "the engine reads the database's {property}, which the fingerprint doesn't");
            }
        }
    }
}
