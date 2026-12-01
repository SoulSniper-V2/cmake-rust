add_library(first STATIC first.c)
add_library(second STATIC second.c)
add_library(third STATIC third.c)
target_link_libraries(first PRIVATE third)
