update tenant t set slug = t.slug from tenant a left join plain p on p.id = a.id + 1 where t.id = a.id returning t.*, p.name as joined_name
