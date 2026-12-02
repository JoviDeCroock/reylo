-- file 1 of 2
do $$
begin
  if exists (select 1 from notes where not (body <> 'head
blue
red
tail')) then
    raise exception 'existing rows in notes violate check constraint "notes_body_check"'
      using errcode = 'check_violation', schema = 'public', table = 'notes', constraint = 'notes_body_check';
  end if;
end $$;
alter table notes drop constraint notes_body_check;
alter table notes add constraint notes_body_check check (body <> 'head
blue
red
tail') not valid;
-- file 2 of 2
alter table notes validate constraint notes_body_check;
