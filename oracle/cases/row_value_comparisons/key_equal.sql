select v from e where (id, inserted_at) = (:id::bigint, :at::timestamptz)
