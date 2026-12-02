select v from e where id = (select r.b from (select x.label, x.id from d x where x.label = :label) as r(a, b)) and inserted_at = :at::timestamptz
