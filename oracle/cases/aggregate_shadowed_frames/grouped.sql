select id, max(k) as m, max(k) filter (where k > 1) as filtered from t group by id
