select (id, v) = (1, 'a') as same, (parent, v) = (1, 'a') as same_parent, (id, v) in ((1, 'a'), (2, 'c')) as listed, ((id, v), parent) = ((1, 'a'), 1) as nested, (id, v) < (2, 'a') as before from e
