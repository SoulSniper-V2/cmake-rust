add_library(t1 STATIC EXCLUDE_FROM_ALL t1.c)
target_link_libraries(t1 PRIVATE t0)
