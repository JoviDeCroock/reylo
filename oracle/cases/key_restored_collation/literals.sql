select id from literals where left(k, octet_length(nullif(code, '-'::text)))::ci_text = 'a'
