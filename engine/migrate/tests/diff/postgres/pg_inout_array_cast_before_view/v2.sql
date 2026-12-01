create type lvl as enum ('1', '2');
create table ranks (id integer primary key, ls lvl[] not null);
create cast (lvl[] as integer[]) with inout;
create view rank_numbers as select id, ls::integer[] as ns from ranks;
