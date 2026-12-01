-- A name qualified with a schema is that schema's: a stored function there is no built-in and no
-- aggregate, whatever it is called, and a table there has keys of its own. `reylo_oracle_app.users`
-- has no key and holds the same `id` twice; its `count` returns its argument, and its
-- `json_object` returns NULL. In this schema a stored function `count` is reached by a name in
-- backticks; a space before the parenthesis reaches it only without IGNORE_SPACE, which mysql2's
-- session has (mysql_no_ignore_space has the other). A table named with this schema, the session's
-- own, is the table of its bare name, with the same keys and columns (`own_schema_…`), but beside a
-- WITH query of its name, which the bare name would read; a function named with it is the stored one.
-- A column a subquery names alone is its own table's where that table, of any database, has it
-- (`qualified_other_table_in_subquery`), and the outer query's where it has none (`reylo_oracle_app.tags`).
-- A column named with this schema is the session's table's, where an alias of the table's name in
-- another scope would take the bare `users.email`; `dual` alone is no table, and `order` no name.
drop database if exists reylo_oracle_app;
create database reylo_oracle_app;
create table reylo_oracle_app.users (id bigint not null, email varchar(40));
create table reylo_oracle_app.tags (id bigint not null);
insert into reylo_oracle_app.users values (1, 'a'), (1, 'b'), (2, 'a');
create function reylo_oracle_app.count(x bigint) returns bigint deterministic return x;
create function reylo_oracle_app.json_object(k varchar(10), v bigint) returns json deterministic return null;
create function reylo_oracle_app.json_arrayagg(v bigint) returns json deterministic return null;
create function reylo_oracle_app.lower(s varchar(40)) returns varchar(40) not deterministic no sql return elt(1 + floor(rand() * 3), 'a', 'b', '1');
create function reylo_oracle_app.coalesce(a json, b json) returns json deterministic return null;
create table users (id bigint primary key, email varchar(40) unique, name varchar(20) not null);
create table posts (id bigint primary key, user_id bigint not null, title varchar(20) not null);
create table `dual` (id bigint primary key, v int not null);
create table `order` (id bigint primary key, v int not null);
create function `count`(x bigint) returns bigint deterministic return x;
create function `max`(x bigint) returns bigint deterministic return x;
