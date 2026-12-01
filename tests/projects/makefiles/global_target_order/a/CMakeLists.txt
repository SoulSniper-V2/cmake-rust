add_library(early STATIC early.c)
target_link_libraries(early PRIVATE second)
