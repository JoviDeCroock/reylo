update tenant t set name = :name from (select id as source_id, note as source_note from tenant union all select id, note from plain) a where t.id = a.source_id returning *
