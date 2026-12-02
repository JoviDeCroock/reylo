select v from e where id = (select r.y from (select (row(1, 2::float8)::pair).*, 0::bigint) as r(x, y, z)) and inserted_at = :at::timestamptz
