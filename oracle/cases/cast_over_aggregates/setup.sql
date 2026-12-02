-- A cast to a number or a boolean turns a JSON null into NULL, so a cast of a value is non-null only
-- where the value is no jsonb for certain, which its type says whether or not the value itself may
-- be NULL: an aggregate outside a group, filtered or over a frame that may be empty, which is NULL
-- over no rows and otherwise of the type it is in a group, and a column read in a subquery, of the
-- type the catalog gives it. `coalesce` of such a value and a constant is non-null, cast or not.
create table t (id bigint primary key, k int not null, n numeric, flag bool not null, j jsonb, label text not null);
insert into t values (1, 1, 1.5, true, '1', 'a'), (2, 1, null, false, 'null', 'b'), (3, 2, 2, true, null, 'c');
create table empty (id bigint primary key, k int not null, flag bool not null);
