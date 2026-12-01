select id, (select count(reylo_oracle_mysql_qualified_names
.users.id) from reylo_oracle_mysql_qualified_names.users) as n
from reylo_oracle_mysql_qualified_names
.users where id = :id
