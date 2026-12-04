with c1 as (select 'orgs_1' as source, name as label from orgs),
c2 as (select 'users_2' as source, name as label from users),
c3 as (select 'products_3' as source, sku as label from products),
c4 as (select 'products_4' as source, name as label from products),
c5 as (select 'orders_5' as source, status::text as label from orders),
c6 as (select 'reviews_6' as source, rating::text as label from reviews),
c7 as (select 'users_7' as source, role::text as label from users),
c8 as (select 'orgs_8' as source, plan::text as label from orgs),
c9 as (select 'orgs_9' as source, name as label from orgs),
c10 as (select 'users_10' as source, name as label from users),
c11 as (select 'products_11' as source, sku as label from products),
c12 as (select 'products_12' as source, name as label from products),
c13 as (select 'orders_13' as source, status::text as label from orders),
c14 as (select 'reviews_14' as source, rating::text as label from reviews),
c15 as (select 'users_15' as source, role::text as label from users),
c16 as (select 'orgs_16' as source, plan::text as label from orgs)
select * from c1
union all
select * from c2
union all
select * from c3
union all
select * from c4
union all
select * from c5
union all
select * from c6
union all
select * from c7
union all
select * from c8
union all
select * from c9
union all
select * from c10
union all
select * from c11
union all
select * from c12
union all
select * from c13
union all
select * from c14
union all
select * from c15
union all
select * from c16
