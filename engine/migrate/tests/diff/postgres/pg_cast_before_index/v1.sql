create type mood as enum ('a', 'b');
create function mood_text(mood) returns text language sql immutable as $$ select case when $1 = 'a' then 'a' else 'b' end $$;
create table moods (id integer primary key, m mood not null);
