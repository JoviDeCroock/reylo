-- A column the catalog lets hold NULL may still refuse it: through a domain declared NOT NULL, a
-- domain that checks VALUE IS NOT NULL, or a CHECK that tests the column IS NOT NULL. Until
-- 2026-10-21 a bare parameter written whole to such a column was typed nullable, and the database
-- refused the NULL the caller was allowed to pass ("domain required_email does not allow null
-- values", a check violation). A bare parameter written whole, by VALUES, by the SELECT that feeds
-- an INSERT, by SET or by a row value, takes the column's nullability, read from its NOT NULL, its
-- domains and its CHECKs, so each one here is a value but `note`'s; a cast one is a value; one cast
-- to `nullable(…)` may be null. The oracle binds NULL to every parameter typed nullable and fails the
-- case where the database refuses it with a NOT NULL or a CHECK violation.
create domain required_email as text not null;
create domain present_text as text check (value is not null);
create table accounts (id int primary key, email required_email, nickname text check (nickname is not null), note text, tag present_text);
insert into accounts values (1, 'ada@example.com', 'ada', null, 'x');
-- A view's column may refuse NULL, by its table or a rule or trigger behind it, but need not: a
-- parameter cast to `nullable(…)` may be null there, with no error at the parameter. Postgres takes
-- the NULL through `nullable_view`.
create table nullable_base (id int primary key, n int);
create view nullable_view as select * from nullable_base;
-- A NOT NULL generated column refuses NULL in what it computes, so a column its expression is NULL
-- for wherever that column is NULL refuses it too: `nu` through `g`'s `nu + 1`, `ns` through `j`'s
-- `upper`. `h` reads `nv` through `coalesce`, which a NULL passes, so `nv` may be NULL, and `l`
-- reads `nl` through `||`, which is no strict operator for every type, so `nl` is typed nullable.
create table measures (id int primary key, nn int not null, nu int, g int generated always as (nu + 1) stored not null, nv int, h int generated always as (coalesce(nv, 0)) stored not null, ns text, j text generated always as (upper(ns)) stored not null, nl text, l text generated always as ('x' || nl) stored);
-- A CASE is NULL wherever a column is where each result it can give is: `ga`, `gb` and `gd` refuse a NULL `a`, `b` and `d` whichever WHEN holds, a NULL cast or not, and `gc`'s ELSE gives 0 for a NULL `c`.
create table cased (id int primary key, a int, b int, c int, d int, ga int generated always as (case when a is null then null else a end) stored not null, gb int generated always as (case when b > 0 then b * 2 else b - 1 end) stored not null, gc int generated always as (case when c is null then 0 else c end) stored not null, gd int generated always as (case when d is null then cast(null as int) else d end) stored not null);
-- A generated column a CHECK tests IS NOT NULL refuses NULL as a NOT NULL one does, so `a` and `b`
-- refuse NULL; `c` reaches its column through `coalesce`, and the CHECK on `gd` tests no NULL.
create table checked (id int primary key, a text, b int, c int, d text, ga text generated always as (upper(a)) stored, gb int generated always as (b * 2) stored, gc int generated always as (coalesce(c, 0)) stored, gd text generated always as (lower(d)) stored, check (ga is not null), constraint gb_set check (gb is not null and gb > -100), check (gc is not null), check (gd <> ''));
