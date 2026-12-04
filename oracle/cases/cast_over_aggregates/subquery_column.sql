select coalesce((select flag from t order by id limit 1), false)::bool as b, coalesce((select k from t where id = 99), 0)::int4 as k, coalesce((select max(id) from t), 0)::int8 as m
