insert into plain (id, name) select a.id + 10, a.name from plain a left join plain b on b.id = a.id + 1 returning id, name, note
