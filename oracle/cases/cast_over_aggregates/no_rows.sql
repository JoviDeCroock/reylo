select coalesce(min(id), 0)::bigint as mn, coalesce(bool_or(flag), false)::bool as b, coalesce(sum(k), 0)::numeric as s from empty
