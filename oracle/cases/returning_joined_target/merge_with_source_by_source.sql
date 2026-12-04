with w as (select 1 as x) merge into tenant t using w on t.id = w.x when not matched by source then delete returning w.x, t.id
