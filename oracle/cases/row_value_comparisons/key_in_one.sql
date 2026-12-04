select v from e where (id, inserted_at) in ((:id::bigint, :at::timestamptz))
