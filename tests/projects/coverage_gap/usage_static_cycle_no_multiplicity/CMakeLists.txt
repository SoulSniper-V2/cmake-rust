cmake_minimum_required(VERSION 3.20)
project(Pusagestaticcyclenomultiplicity C)

add_library(a STATIC a.c)
add_library(b STATIC b.c)
target_link_libraries(a PUBLIC b)
target_link_libraries(b PUBLIC a)
add_executable(app main.c)
target_link_libraries(app PRIVATE a)
