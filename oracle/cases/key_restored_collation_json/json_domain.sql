select id from docs where json_value(doc, '$."c"' returning ci_text) = 'a'
