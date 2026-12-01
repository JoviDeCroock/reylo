select t.id from two t join own_bounds o on t.code = lower(o.r) and t.k::ci_text = 'x'
