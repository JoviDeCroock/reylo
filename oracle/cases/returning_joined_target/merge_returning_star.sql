merge into tenant t using (select b.id as source_id, b.name as source_name from (select 1) z left join tenant b on false) s on true when matched then update set name = 'x' returning *
