SELECT if((SELECT count() FROM numbers(0)) = {p:UInt8}, CAST(NULL AS Nullable(Float64)), avg(id)) AS a FROM users
