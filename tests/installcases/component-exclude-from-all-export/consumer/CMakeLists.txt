cmake_minimum_required(VERSION 4.1)
project(consumer C)

find_package(comp  CONFIG REQUIRED)
message(STATUS "found=${comp_FOUND} version=${comp_VERSION}")
add_executable(app main.c)
target_link_libraries(app PRIVATE cp::core)
