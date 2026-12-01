create cast (lvl as integer) with inout;
create view level_numbers as select id, l::integer as n from levels;
