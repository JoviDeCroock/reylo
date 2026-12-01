select id from wrapped where substr(email::ci_text::text, 1) = 'a'
