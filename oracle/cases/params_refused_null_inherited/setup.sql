-- A NOT NULL generated column refuses NULL in what it computes in every relation a write may put a
-- row in, each as it computes the column: a partition may compute it by another expression than
-- its parent's, and a partitioned table holds no row itself. `gen_strict`'s partition computes `g`
-- as `x + 1` under the parent's `coalesce(x, 0)`, so its `x` refuses NULL. `gen_loose`'s only
-- partition computes `g` as `coalesce(x, 0)` under the parent's `x + 1`, so its `x` may be NULL.
-- `gen_base`'s `g` is NOT NULL NO INHERIT, so its child `gen_child` takes NULL in `g` while
-- `gen_base`'s own rows refuse it, and an UPDATE of `gen_base` reaches both: its `x` refuses NULL.
-- `gen_kid` adds a NOT NULL generated column of its own over `gen_par`'s `x`, which an UPDATE of
-- `gen_par` reaches, so `x` refuses NULL there too, but an INSERT into `gen_par` puts its row in
-- `gen_par` alone, where `x` may be NULL. `gen_ckid`'s generated column refuses NULL by a CHECK,
-- which counts as its NOT NULL would.
create table gen_strict (k int, x int, g int generated always as (coalesce(x, 0)) stored not null) partition by list (k);
create table gen_strict_one partition of gen_strict (g generated always as (x + 1) stored) for values in (1);
create table gen_strict_rest partition of gen_strict default;
create table gen_loose (k int, x int, g int generated always as (x + 1) stored not null) partition by list (k);
create table gen_loose_rest partition of gen_loose (g generated always as (coalesce(x, 0)) stored) default;
create table gen_base (x int, g int generated always as (x + 1) stored not null no inherit);
create table gen_child () inherits (gen_base);
create table gen_par (x int);
create table gen_kid (g int generated always as (x + 1) stored not null) inherits (gen_par);
create table gen_cpar (x text);
create table gen_ckid (g text generated always as (upper(x)) stored check (g is not null)) inherits (gen_cpar);
