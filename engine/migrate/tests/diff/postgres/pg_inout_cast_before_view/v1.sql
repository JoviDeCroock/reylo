create type lvl as enum ('1', '2');
create table levels (id integer primary key, l lvl not null);
