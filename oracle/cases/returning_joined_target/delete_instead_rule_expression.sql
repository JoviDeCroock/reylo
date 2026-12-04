delete from ruled where id = :id returning upper(name) as shouted, id + 1 as next_id
