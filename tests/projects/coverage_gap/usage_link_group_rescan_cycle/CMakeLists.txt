cmake_minimum_required(VERSION 3.20)
project(Pusagelinkgrouprescancycle C)

add_library(a STATIC a.c)
add_library(b STATIC b.c)
target_link_libraries(a PRIVATE b)
target_link_libraries(b PRIVATE a)
add_executable(app main.c)
target_link_libraries(app PRIVATE "$<LINK_GROUP:RESCAN,a,b>")
