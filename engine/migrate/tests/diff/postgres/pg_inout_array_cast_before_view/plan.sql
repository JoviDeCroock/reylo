create cast (lvl[] as integer[]) with inout;
create view rank_numbers as select id, ls::integer[] as ns from ranks;
