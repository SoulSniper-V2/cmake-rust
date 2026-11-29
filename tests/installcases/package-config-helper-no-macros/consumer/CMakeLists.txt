cmake_minimum_required(VERSION 4.1)
project(consumer C)

find_package(helperpkg 4.5.6 EXACT CONFIG REQUIRED)
message(STATUS "found=${helperpkg_FOUND} version=${helperpkg_VERSION}")
add_executable(app main.c)
target_link_libraries(app PRIVATE hp::core)
