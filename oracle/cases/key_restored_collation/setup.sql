-- An index on one string column cast to a domain over a string type, and on nothing else, compares
-- under the domain's own collation, and is a key where that is the index's and the statement
-- spells the cast node for node. `ci` finds 'a' and 'A' equal and 'a' and 'á' apart; `loose` finds all
-- three equal. A part beside one and a predicate under `ci` keep no key: a value whose collation
-- is not seen, as a range's bound, may compare them under another. SQL/JSON's are
-- key_restored_collation_json's, on Postgres 17 and later.
create collation ci (provider = icu, locale = 'und-u-ks-level2', deterministic = false);
create collation loose (provider = icu, locale = 'und-u-ks-level1', deterministic = false);
create domain ci_text as text collate ci;
create domain ci_code as ci_text check (value <> '');
create table own (id int primary key, email text not null);
create unique index on own ((email::ci_text));
insert into own values (1, 'a'), (2, 'á'), (3, 'b');
create table nested (id int primary key, email text not null);
create unique index on nested ((email::ci_code));
insert into nested values (1, 'a'), (2, 'á');
-- Unique under "C", and compared under `ci`.
create table other (id int primary key, email text not null);
create unique index on other ((email::ci_text) collate "C");
insert into other values (1, 'a'), (2, 'A');
-- Unique under `ci`, and compared under `loose`, which the domain's collation gives way to.
create table beside (id int primary key, email text not null, kind text not null);
create unique index on beside ((lower(email)), (kind::ci_text));
insert into beside values (1, 'a', 'x'), (2, 'a', 'y'), (3, 'á', 'x');
create table part (id int primary key, email text not null, kind text not null);
create unique index on part ((lower(email))) where kind = 'x' collate ci;
insert into part values (1, 'a', 'x'), (2, 'á', 'X'), (3, 'a', 'y'), (4, 'A', 'y');
-- A part whose own words bring `ci` in, under an index that tells its values apart.
create table inner_collate (id int primary key, email text not null);
create unique index on inner_collate (((email collate ci) || '!') collate "C");
insert into inner_collate values (1, 'a'), (2, 'A');
create table wrapped (id int primary key, email text not null);
create unique index on wrapped ((substr(email::ci_text, 1)) collate "C");
insert into wrapped values (1, 'a'), (2, 'A');
-- A function of a user's takes its argument as the domain with no cast written.
create function keep(v ci_text) returns text language sql immutable as $$ select v::text $$;
create table implicit (id int primary key, email text not null, kind text not null);
create unique index on implicit ((keep(email)) collate "C") where kind = 'x' collate ci;
insert into implicit values (1, 'a', 'x'), (2, 'A', 'x');
-- A column under `ci` in the predicate is one a part may read.
create table ci_column (id int primary key, email text collate ci not null);
create unique index on ci_column ((lower(email)) collate "C") where email <> 'z';
insert into ci_column values (1, 'a'), (2, 'á');
create table tags (id int primary key, name text collate ci not null, plain text not null);
insert into tags values (1, 'a', 'a');
-- A cast of a literal inside the cast's operand makes it another expression: 'a' is four bytes as a
-- char(4) and one as a text.
create table literals (id int primary key, code char(4) not null, k text not null);
create unique index on literals ((left(k, octet_length(nullif(code, '-'::bpchar)))::ci_text));
insert into literals values (1, 'a', 'aaab'), (2, 'a', 'aaac');
-- A range over a domain brings its bound's collation with nothing written, and so does a call on it.
create domain lo_text as text collate loose;
create type ci_range as range (subtype = ci_text);
create type lo_range as range (subtype = lo_text);
create table bounds (id int primary key, r ci_range not null);
create unique index on bounds ((lower(r)) collate "C");
insert into bounds values (1, '[a,b]'), (2, '[A,b]');
create table own_bounds (id int primary key, r lo_range not null, arr ci_text[] collate loose not null);
insert into own_bounds values (1, '[a,b]', '{a}');
-- A cast to an array of the domain takes its operand's collation, which is another.
create table arrays (id int primary key, tags text[] collate "C" not null);
create unique index on arrays ((tags::ci_text[]) collate ci);
insert into arrays values (1, '{a}'), (2, '{á}');
create domain ci_array as ci_text[];
create table domain_arrays (id int primary key, tags ci_array collate "default" not null);
create unique index on domain_arrays ((tags::ci_text[]) collate ci);
insert into domain_arrays values (1, '{a}'), (2, '{á}');
-- Another part of the index, or its predicate, is read by rules of its own.
create table two (id int primary key, code text not null, k text not null);
create unique index on two (code, (k::ci_text));
insert into two values (1, 'a', 'x'), (2, 'A', 'x');
create table predicate (id int primary key, code char(4) not null, k text not null);
create unique index on predicate ((k::ci_text)) where octet_length(nullif(code, 'x'::bpchar)) < 2;
insert into predicate values (1, 'a', 'x'), (2, 'b', 'x');
-- A whole row prints as a column of the table's name, which the statement may give another table.
create table t (id int primary key, email text not null);
create function t_text(t) returns text language sql immutable as $$ select $1.email $$;
create cast (t as text) with function t_text(t);
create unique index on t (((t.*)::ci_text));
create table u (id int primary key, email text not null);
create function u_text(u) returns text language sql immutable as $$ select $1.email $$;
create cast (u as text) with function u_text(u);
insert into t values (1, 'a'), (2, 'b');
insert into u values (1, 'a');
-- A user's cast can be replaced by another under the index, which keeps the one it was made with.
create type mood as enum ('a', 'b');
create function mood_text(mood) returns text language sql immutable as $$ select case when $1 = 'a' then 'a' else 'b' end $$;
create cast (mood as text) with function mood_text(mood);
create table moods (id int primary key, m mood not null);
create unique index on moods ((m::ci_text));
insert into moods values (1, 'a'), (2, 'b');
drop cast (mood as text);
create function mood_z(mood) returns text language sql immutable as $$ select 'z'::text $$;
create cast (mood as text) with function mood_z(mood);
-- A column may be named as an expression prints: it is that column, never the expression, and its
-- type is never an expression's.
create type cc as (f text);
create table named (id int primary key, x text not null, "(lower(x))" cc not null);
create unique index on named ((lower(x)));
create function cc_one(cc) returns text language sql immutable as $$ select $1.f $$;
create cast (cc as text) with function cc_one(cc);
create unique index on named (("(lower(x))"::ci_text));
insert into named values (1, 'p', '(a)'), (2, 'q', '(b)');
drop cast (cc as text);
create function cc_z(cc) returns text language sql immutable as $$ select 'z'::text $$;
create cast (cc as text) with function cc_z(cc);
create table as_column (id int primary key, x text not null, "(lower(x))" text not null unique);
insert into as_column values (1, 'A', 'p'), (2, 'a', 'q');
-- A varchar or char column cast to the domain is a key too.
create table widths (id int primary key, v varchar(10) not null, c char(3) not null);
create unique index on widths ((v::ci_text));
create table padded (id int primary key, c char(3) not null);
create unique index on padded ((c::ci_text));
insert into widths values (1, 'a', 'x'), (2, 'b', 'y');
insert into padded values (1, 'a'), (2, 'b');
-- An integer cast to the domain is written by the integer's own text, whatever the collation.
create table ints (id int primary key, n int not null);
create unique index on ints ((n::ci_text));
insert into ints values (1, 1), (2, 2);
