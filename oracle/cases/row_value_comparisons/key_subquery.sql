select v from e where (id, inserted_at) = (select x.id, x.inserted_at from d x where x.label = :label)
