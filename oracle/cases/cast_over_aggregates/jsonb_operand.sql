select coalesce(any_value(j), '0')::int4 as a, coalesce((select j from t where id = 2), '0')::int4 as b from t
