add_library(dep SHARED dep.c)
set_property(TARGET dep PROPERTY DEPRECATION "dep is old")
