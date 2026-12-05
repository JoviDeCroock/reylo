select ifnull(null, :p) as c from t0 where case when id = 1 then null else vc end = vc
