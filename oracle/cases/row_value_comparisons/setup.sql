-- A row compared field by field is the comparisons Postgres makes of it: `(a, b) = (c, d)` is
-- `a = c AND b = d`, `<>` their OR, and an IN list of rows the OR of each row's comparisons
-- (`NOT IN` the AND). A key matched that way pins a row, a join on a key that way reads a row per
-- row, and a WHERE that way is strict in each field and reduces an outer join, as written with
-- AND. A row compared with a subquery's one row is each field against that field of the row, so a
-- key matched by an uncorrelated subquery pins a row, and one correlated with the row pins none. A
-- row whose field is a row, and an ordering comparison, are left as they are.
create table e (id bigint not null, inserted_at timestamptz not null, v text not null, parent bigint, primary key (id, inserted_at));
insert into e values (1, '2026-01-01', 'a', null), (1, '2026-01-02', 'b', 1), (2, '2026-01-01', 'c', 1);
create table d (id bigint not null, inserted_at timestamptz not null, label text not null, primary key (id, inserted_at));
insert into d values (1, '2026-01-01', 'x'), (1, '2026-01-02', 'y');
-- A derived table's column renamed by position is the target at its place only where every target is
-- one column: `(x).*` is as many as the row has fields.
create type pair as (a int, b float8);
