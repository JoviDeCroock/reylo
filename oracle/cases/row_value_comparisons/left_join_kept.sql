select l.v, x.label from e l left join d x on (l.parent, l.inserted_at) = (x.id, x.inserted_at) where (l.id, l.inserted_at) = (:id::bigint, :at::timestamptz)
