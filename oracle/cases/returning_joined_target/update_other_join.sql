update tenant t set name = :name from plain a left join tenant b on b.id = a.id + 1 where t.id = a.id returning t.id, t.name, b.name as next_name
