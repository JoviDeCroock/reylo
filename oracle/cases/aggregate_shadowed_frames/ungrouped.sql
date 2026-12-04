select coalesce(max(k), 0)::int8 as m, max(k) as bare from t
