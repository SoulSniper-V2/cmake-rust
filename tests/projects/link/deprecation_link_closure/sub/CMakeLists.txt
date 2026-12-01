add_executable(consumer ../main.c)
add_library(middle STATIC ../f.c)
target_link_libraries(middle PUBLIC dep)
target_link_libraries(consumer PRIVATE middle)
