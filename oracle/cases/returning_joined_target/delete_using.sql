delete from plain t using plain a left join plain b on b.id = a.id + 1 where t.id = a.id returning t.id, t.name, t.note, b.name as next_name
