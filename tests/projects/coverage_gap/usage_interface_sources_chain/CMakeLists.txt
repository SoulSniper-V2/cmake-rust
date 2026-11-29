cmake_minimum_required(VERSION 3.20)
project(Pusageinterfacesourceschain C)

add_library(iface INTERFACE)
target_sources(iface INTERFACE ${CMAKE_CURRENT_SOURCE_DIR}/a.c)
add_library(mid STATIC b.c)
target_link_libraries(mid PUBLIC iface)
add_executable(app main.c)
target_link_libraries(app PRIVATE mid)
