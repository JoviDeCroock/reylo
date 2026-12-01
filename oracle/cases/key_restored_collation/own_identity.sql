select t.plain, o.email from own o join tags t on o.email::ci_text = t.plain where t.id = 1
