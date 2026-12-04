-- MySQL types a parameter from the first operand beside it that is no parameter, and a bare NULL
-- there gives it NULL's own type, a binary string, as a binary column beside it does. Over a
-- prepared statement a column such a parameter reaches follows the prepare's guess, whatever is
-- bound, and with the value written into the text it follows the value: `X''` gives bytes and
-- `'a'` text. Such a parameter is refused, unless a binary column, a cast or a binary literal types
-- it, which the server shows by keeping it binary where each NULL is a `CAST(NULL AS CHAR)`.
create table t0 (id int primary key, vb varbinary(10), vc varchar(10));
insert into t0 values (1, x'01', 'a'), (2, null, null);
