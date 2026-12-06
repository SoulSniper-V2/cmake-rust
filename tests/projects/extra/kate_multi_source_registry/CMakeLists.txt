cmake_minimum_required(VERSION 4.1)
project(KateMultiSources C)
set(CMAKE_KATE_FILES_MODE LIST)

add_library(dep STATIC dep.c)
set_property(TARGET dep PROPERTY DEPRECATION "Use another library")

# Kate lists sources already present on the makefile after generation.
# A fresh source query for the empty configuration would also resolve
# the PUBLIC link of the object library in that configuration.
add_library(objects OBJECT objs.c "$<$<CONFIG:Debug>:debug.c>")
target_link_libraries(objects PUBLIC dep)
add_executable(app main.c)
target_link_libraries(app PRIVATE objects)
