select id from implicit where keep(email::ci_text) = 'a' and kind = 'x' collate ci
