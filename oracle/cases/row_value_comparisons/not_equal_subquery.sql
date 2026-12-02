select parent from e where (parent, v) <> (select 1::bigint, 'a'::text)
