SELECT CASE WHEN upper('a') IN ('a') THEN (SELECT 'a' FROM unnamed) WHEN 1 = 1 THEN 'a' END AS c
