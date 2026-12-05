select max(ifnull(null, :explicit)) as a, min(case when id = 1 then :implicit end) as c from t0
