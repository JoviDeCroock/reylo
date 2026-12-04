create type lvl as enum ('1', '2');
create table levels (id integer primary key, l lvl not null);
create cast (lvl as integer) with inout;
create view level_numbers as select id, l::integer as n from levels;
