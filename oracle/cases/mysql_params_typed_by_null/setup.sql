-- MySQL types a parameter from the first operand beside it that is no parameter, and a bare NULL
-- there gives it NULL's own type, a binary string, as a binary column beside it does. Over a
-- prepared statement a column such a parameter reaches follows the prepare's guess, whatever is
-- bound, and with the value written into the text it follows the value: `X''` gives bytes and
-- `'a'` text. Such a parameter is refused, unless a binary column, a cast or a binary literal types
-- it, which the server shows by keeping it binary where each NULL is a `NULLIF('', '')`, a NULL of text
-- that takes the collation beside it: `CAST(NULL AS CHAR)` would bring the session's, which a
-- comparison with a column of another refuses.
-- A CASE with no ELSE gives a NULL too, which types an aggregate over it as a binary string where
-- it leaves the parameter text: `min(case when … then :p end)` is refused, and so would be the same
-- CASE with its ELSE NULL written, while the CASE alone, which the server types as text, stands.
create table t0 (id int primary key, vb varbinary(10), vc varchar(10));
insert into t0 values (1, x'01', 'a'), (2, null, null);
