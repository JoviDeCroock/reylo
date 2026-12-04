select v from e where row(id, inserted_at) = row(:id::bigint, :at::timestamptz)
