select slug from tenant a(id, other, other_slug), (plain p left join tenant b on false) as j
