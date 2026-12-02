select id, c from cased where case when c is null then null else c end > 0
