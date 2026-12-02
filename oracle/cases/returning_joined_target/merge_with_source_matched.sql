with w as (select 1 as x) merge into tenant t using w on t.id = w.x when matched then update set name = 'x' returning w.x, t.id
