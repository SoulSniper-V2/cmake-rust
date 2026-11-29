cmake_minimum_required(VERSION 3.20)
project(ObjectOutputsSource C)
add_executable(app main.c extra.s)
set_source_files_properties(extra.s PROPERTIES OBJECT_OUTPUTS "${CMAKE_CURRENT_BINARY_DIR}/extra-objects/one.o;${CMAKE_CURRENT_BINARY_DIR}/extra-objects/two.o")
