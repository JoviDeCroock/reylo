-- file 1 of 2
do $$
begin
  if exists (select 1 from users where not (n > 0)) then
    raise exception 'existing rows in users violate check constraint "n_pos"'
      using errcode = 'check_violation', schema = 'public', table = 'users', constraint = 'n_pos';
  end if;
end $$;
alter table users add constraint n_pos check (n > 0) not valid;
-- file 2 of 2
alter table users validate constraint n_pos;
