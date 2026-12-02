-- A row compared field by field is the comparisons Postgres makes of it: `(a, b) = (c, d)` is
-- `a = c AND b = d`, `<>` their OR, and an IN list of rows the OR of each row's comparisons
-- (`NOT IN` the AND). A key matched that way pins a row, a join on a key that way reads a row per
-- row, and a WHERE that way is strict in each field and reduces an outer join, as written with
-- AND. A row whose field is a row, and an ordering comparison, are left as they are.
create table e (id bigint not null, inserted_at timestamptz not null, v text not null, parent bigint, primary key (id, inserted_at));
insert into e values (1, '2026-01-01', 'a', null), (1, '2026-01-02', 'b', 1), (2, '2026-01-01', 'c', 1);
create table d (id bigint not null, inserted_at timestamptz not null, label text not null, primary key (id, inserted_at));
insert into d values (1, '2026-01-01', 'x'), (1, '2026-01-02', 'y');
