select id from inner_collate where ((email collate ci) || '!'::text) = 'a!'
