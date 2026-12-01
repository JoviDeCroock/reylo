-- file 1 of 2
create cast (mood as text) with function mood_text(mood);
-- file 2 of 2
create unique index concurrently moods_m_text on moods ((m::text));
