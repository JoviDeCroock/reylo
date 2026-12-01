select id from predicate where k::ci_text = 'x' and octet_length(nullif(code, 'x'::text)) < 2
