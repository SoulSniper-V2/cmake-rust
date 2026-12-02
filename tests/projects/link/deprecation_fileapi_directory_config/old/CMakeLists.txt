add_library(old STATIC old.c)
set_property(TARGET old PROPERTY DEPRECATION "old is old")
