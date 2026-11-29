cmake_minimum_required(VERSION 3.20)
project(Pusagelinklibraryininterface C)

add_library(a STATIC a.c)
add_library(iface INTERFACE)
target_link_libraries(iface INTERFACE "$<LINK_LIBRARY:WHOLE_ARCHIVE,a>")
add_executable(app main.c)
target_link_libraries(app PRIVATE iface)
