select case when id = 1 then :label end as label, min(case when id = 1 then :payload end) as payload from t0 group by id
