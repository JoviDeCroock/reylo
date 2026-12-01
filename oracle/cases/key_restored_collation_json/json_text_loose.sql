select id from docs where json_value(doc, '$."t"' returning text) = 'a' collate ci
