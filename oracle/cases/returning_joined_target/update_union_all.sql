update tenant t set name = :name from (select id from tenant union all select id from plain) a where t.id = a.id returning t.id, t.name, t.slug
