select p.title, u.name from reylo_oracle_mysql_qualified_names.posts p left join reylo_oracle_mysql_qualified_names.users u on u.id = p.user_id where p.id = :id
