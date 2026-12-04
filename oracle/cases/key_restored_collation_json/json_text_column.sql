select d.id from docs d join tags t on json_value(d.doc, '$."t"' returning text) = t.name
