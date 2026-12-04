SELECT if(row_number() OVER (ORDER BY sum(id)) > 0, max(id), 0) AS a FROM users
