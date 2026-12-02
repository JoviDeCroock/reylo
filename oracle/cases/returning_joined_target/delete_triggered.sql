delete from tenant t using tenant a left join tenant b on b.id = a.id + 1 where t.id = a.id returning t.*, new.name as gone
