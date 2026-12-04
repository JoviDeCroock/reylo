-- file 1 of 2
do $$
begin
  if exists (select 1 from orders_eu where notes is null) then
    raise exception 'existing rows in orders_eu have null values in column "notes"'
      using errcode = 'not_null_violation', schema = 'public', table = 'orders_eu', column = 'notes';
  end if;
end $$;
create table orders_us partition of orders (
  priority default 10,
  notes not null
) for values in ('us');
alter table orders_asia alter column priority set default 0;
alter table orders_eu add constraint notes_not_null check (notes is not null) not valid;
-- file 2 of 2
alter table orders_eu validate constraint notes_not_null;
alter table orders_eu alter column notes set not null;
alter table orders_eu drop constraint notes_not_null;
