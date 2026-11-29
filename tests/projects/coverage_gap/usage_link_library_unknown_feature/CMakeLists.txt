cmake_minimum_required(VERSION 3.20)
project(Pusagelinklibraryunknownfeature C)

add_library(a STATIC a.c)
add_executable(app main.c)
target_link_libraries(app PRIVATE "$<LINK_LIBRARY:NO_SUCH_FEATURE,a>")
