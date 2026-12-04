-- A write returns rows its target held or was given, never rows an outer join nulls: a join in an
-- UPDATE's FROM, a DELETE's USING, a MERGE's source or an INSERT's SELECT finds the rows to write,
-- so a column RETURNING reads of the target is as the table's constraints say, however the joined
-- relations are nulled or read through a set operation. A row trigger that runs before the write
-- changes nothing of it, as the server checks NOT NULL on the row it stores; a joined relation's
-- columns stay as its join leaves them.
create table tenant (id int primary key, name text not null, slug text not null, note text);
insert into tenant values (1, 'a', 'a', null), (2, 'b', 'b', 'x');
create table plain (id int primary key, name text not null, note text);
insert into plain values (1, 'a', null), (2, 'b', 'y');
create function keep() returns trigger language plpgsql as $$ begin return coalesce(new, old); end $$;
create trigger keep before insert or update or delete on tenant for each row execute function keep();
-- A MERGE brings its source into scope before its target, so its bare `*` is the source's columns
-- first. Under an INSTEAD rule a write's RETURNING is the rule's own, of a DELETE too.
create table ruled (id int primary key, name text not null);
create table sink (id int, name text);
create rule gone as on delete to ruled do instead delete from sink where sink.id = old.id returning sink.id, sink.name;
-- A bare name reads the one item of a FROM that is one table; beside a join whose alias hides its
-- items, it may read the join's nullable side.
