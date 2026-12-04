update tenant t set name = :name from tenant a left join tenant b on b.id = a.id + 1 where t.id = a.id returning old.name as before, new.name as after, b.slug as next_slug
