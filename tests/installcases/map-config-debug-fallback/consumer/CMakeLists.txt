cmake_minimum_required(VERSION 4.1)
project(consumer C)

find_package(mcfg  CONFIG REQUIRED)
message(STATUS "found=${mcfg_FOUND} version=${mcfg_VERSION}")
add_executable(app main.c)
target_link_libraries(app PRIVATE mc::mlib)
