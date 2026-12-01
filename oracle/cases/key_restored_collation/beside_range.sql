select b.id from beside b join own_bounds o on lower(b.email) = lower(o.r) and b.kind::ci_text = 'x'
