update tenant t set name = :name from tenant a left join tenant b on b.id = a.id + 1 where t.id = a.id returning t.id, t.name, t.slug, t.note, b.name as next_name
