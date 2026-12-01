-- SQL/JSON's RETURNING converts to its type with no dependency of the index on it, so a JSON_VALUE
-- part under a collation keeps no key, whatever the collation the index compares it under.
create collation ci (provider = icu, locale = 'und-u-ks-level2', deterministic = false);
create domain ci_text as text collate ci;
create table docs (id int primary key, doc jsonb not null);
create unique index on docs ((json_value(doc, '$.t' returning text)));
create unique index on docs ((json_value(doc, '$.c' returning ci_text)) collate "C");
insert into docs values (1, '{"t": "a", "c": "a"}'), (2, '{"t": "A", "c": "A"}');
create table tags (id int primary key, name text collate ci not null, plain text not null);
insert into tags values (1, 'a', 'a');
