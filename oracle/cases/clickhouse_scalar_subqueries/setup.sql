-- ClickHouse runs a scalar subquery as it describes a statement, and folds the answer in as a
-- constant before it types what reads it: `String` where the subquery finds a row and
-- `Nullable(String)` where it finds none. A column computed from one is typed nullable, and comes
-- back with the `Nullable` or without it.
CREATE TABLE named (id UInt64, name String, tag LowCardinality(String)) ENGINE = MergeTree ORDER BY id;
CREATE TABLE unnamed (id UInt64, name String) ENGINE = MergeTree ORDER BY id;
INSERT INTO named VALUES (1, 'ada', 'pro')
