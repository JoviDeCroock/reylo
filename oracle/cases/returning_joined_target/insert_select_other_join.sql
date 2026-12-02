insert into tenant (id, name, slug) select a.id + 10, a.name, a.name from plain a left join tenant b on b.id = a.id returning id, name, slug, note
