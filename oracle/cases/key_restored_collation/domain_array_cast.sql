select t.id from domain_arrays t join own_bounds o on t.tags::ci_text[] = o.arr where o.id = 1
