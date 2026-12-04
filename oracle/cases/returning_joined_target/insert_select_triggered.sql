insert into tenant (id, name, slug) select a.id + 10, a.name, a.slug from tenant a left join tenant b on b.id = a.id + 1 returning *
