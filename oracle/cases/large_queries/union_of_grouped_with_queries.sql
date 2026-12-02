with g1 as (select name as label, id from orgs),
g2 as (select name as label, id from users),
g3 as (select sku as label, id from products),
g4 as (select name as label, id from products),
g5 as (select status::text as label, id from orders),
g6 as (select rating::text as label, id from reviews),
g7 as (select role::text as label, id from users),
g8 as (select plan::text as label, id from orgs)
select 'orgs_1' as kind, label, count(*) as n, min(id) as first_id from g1 group by label
union all
select 'users_2' as kind, label, count(*) as n, min(id) as first_id from g2 group by label
union all
select 'products_3' as kind, label, count(*) as n, min(id) as first_id from g3 group by label
union all
select 'products_4' as kind, label, count(*) as n, min(id) as first_id from g4 group by label
union all
select 'orders_5' as kind, label, count(*) as n, min(id) as first_id from g5 group by label
union all
select 'reviews_6' as kind, label, count(*) as n, min(id) as first_id from g6 group by label
union all
select 'users_7' as kind, label, count(*) as n, min(id) as first_id from g7 group by label
union all
select 'orgs_8' as kind, label, count(*) as n, min(id) as first_id from g8 group by label
