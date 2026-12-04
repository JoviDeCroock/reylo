select l.v from e l where (l.id, l.inserted_at) = (select x.id, x.inserted_at from e x where x.id = l.id and x.inserted_at = l.inserted_at)
