cmake_minimum_required(VERSION 3.20)
project(Pusagelinkgroupnestedfeature C)

add_library(a STATIC a.c)
add_library(b STATIC b.c)
add_executable(app main.c)
target_link_libraries(app PRIVATE "$<LINK_GROUP:RESCAN,$<LINK_LIBRARY:WHOLE_ARCHIVE,a>,b>")
