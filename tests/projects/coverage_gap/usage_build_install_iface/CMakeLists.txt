cmake_minimum_required(VERSION 3.20)
project(UsageBuildInstall C)

add_library(a STATIC a.c)
target_compile_definitions(a INTERFACE $<BUILD_INTERFACE:BUILD_DEF> $<INSTALL_INTERFACE:INSTALL_DEF>)
target_include_directories(a INTERFACE $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}> $<INSTALL_INTERFACE:include>)
add_executable(app main.c)
target_link_libraries(app PRIVATE a)
