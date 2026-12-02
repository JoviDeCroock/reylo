select coalesce(min(id) over (order by id rows between 1 following and 2 following), 0)::bigint as m from t
