select l.v, x.label, x.id from e l left join d x on (l.parent, l.inserted_at) = (x.id, x.inserted_at) where (x.id, x.label) = (1, 'x')
