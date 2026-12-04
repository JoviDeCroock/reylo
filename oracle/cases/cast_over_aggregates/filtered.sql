select k, coalesce(min(id) filter (where flag), 0)::bigint as m, coalesce(bool_and(flag) filter (where id > 2), true)::bool as b from t group by k
