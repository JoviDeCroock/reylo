select p.id from part p join own_bounds o on lower(p.email) = lower(o.r) and p.kind = 'x' collate ci
