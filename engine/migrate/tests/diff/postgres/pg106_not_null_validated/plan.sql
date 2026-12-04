-- file 1 of 2
do $$
begin
  if exists (select 1 from users where phone is null) then
    raise exception 'existing rows in users have null values in column "phone"'
      using errcode = 'not_null_violation', schema = 'public', table = 'users', column = 'phone';
  end if;
end $$;
alter table users add constraint phone_not_null check (phone is not null) not valid;
-- file 2 of 2
alter table users validate constraint phone_not_null;
alter table users alter column phone set not null;
alter table users drop constraint phone_not_null;
