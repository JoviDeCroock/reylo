select coalesce(string_agg('1', ''), '0')::numeric as digits, coalesce(string_agg('1', '') filter (where flag), '0')::numeric as filtered from t
