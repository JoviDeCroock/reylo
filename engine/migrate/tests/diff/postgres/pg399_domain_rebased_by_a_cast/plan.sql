-- loses data: jobs.e changes from text to integer with its domain public.element, which stores text that reads as a number as that number ('007' becomes 7)
-- loses data: jobs.many changes from text to integer with its domain public.element, which stores text that reads as a number as that number ('007' becomes 7)
-- loses data: jobs.vals changes from text to integer with its domain public.element, which stores text that reads as a number as that number ('007' becomes 7)
alter domain element rename to element__old;
create domain element as integer;
alter domain element_list rename to element_list__old;
create domain element_list as element[];
alter table jobs alter column vals type element_list using vals::element_list;
alter table jobs alter column e type element using e::element;
alter table jobs alter column many type element[] using many::element[];
drop domain element_list__old;
drop domain element__old;
