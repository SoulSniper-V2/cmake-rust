cmake_minimum_required(VERSION 4.1)
project(consumer C)

find_package(vpkg 2.3.4...<2.3.5 CONFIG REQUIRED)
message(STATUS "found=${vpkg_FOUND} version=${vpkg_VERSION}")
add_executable(app main.c)
target_link_libraries(app PRIVATE vp::core)
