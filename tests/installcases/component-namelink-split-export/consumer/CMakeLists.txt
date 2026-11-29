cmake_minimum_required(VERSION 4.1)
project(consumer C)

find_package(nl  CONFIG REQUIRED)
message(STATUS "found=${nl_FOUND} version=${nl_VERSION}")
add_executable(app main.c)
target_link_libraries(app PRIVATE nl::v)
