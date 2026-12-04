select s.id from (select id, tags::ci_text[] as e from arrays) s join own_bounds o on s.e = o.arr where o.id = 1
