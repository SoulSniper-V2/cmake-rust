cmake_minimum_required(VERSION 4.1)
project(x C)
add_executable(app main.c)
set_property(TARGET app PROPERTY LINK_DEPENDS "$<$<LINK_LANGUAGE:C>:${CMAKE_CURRENT_SOURCE_DIR}/main.c>")
