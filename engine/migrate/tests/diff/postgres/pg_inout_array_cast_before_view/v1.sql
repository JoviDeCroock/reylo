create type lvl as enum ('1', '2');
create table ranks (id integer primary key, ls lvl[] not null);
