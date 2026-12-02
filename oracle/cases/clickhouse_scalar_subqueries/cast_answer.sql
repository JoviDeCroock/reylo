SELECT CAST((SELECT [toInt32(id)] FROM named LIMIT 1) AS Array(Int32)) AS a
