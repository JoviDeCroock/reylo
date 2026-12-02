select max(k) over (order by id rows between unbounded preceding and current row) as m, max(k) over (order by id rows between 1 following and 2 following) as later from t
