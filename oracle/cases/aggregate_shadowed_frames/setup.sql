-- A built-in aggregate whose name a user's aggregate over another type shares reads as the
-- built-in does where its argument's type resolves the call to it: under a plain GROUP BY, or over
-- a window frame that always holds the current row, it has its rows and is NULL only as its
-- argument is; filtered, over another frame or outside a group it may see no rows and be NULL.
create aggregate max(bool) (sfunc = boolor_statefunc, stype = bool);
create table t (id int primary key, k int not null, j jsonb);
insert into t values (1, 1, null), (2, 2, '"a"');
