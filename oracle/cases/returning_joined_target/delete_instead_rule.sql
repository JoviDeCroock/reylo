delete from ruled r using ruled a left join ruled b on b.id = a.id + 1 where r.id = a.id returning r.id, r.name
