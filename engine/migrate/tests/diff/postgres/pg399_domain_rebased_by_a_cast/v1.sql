create domain element as text;
create domain element_list as element[];
create table jobs (id integer primary key, e element, vals element_list, many element[]);
