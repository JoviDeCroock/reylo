merge into tenant t using (select a.id from tenant a left join tenant b on b.id = a.id + 1) s on t.id = s.id when matched then update set name = 'x' returning t.id, t.name, t.slug
