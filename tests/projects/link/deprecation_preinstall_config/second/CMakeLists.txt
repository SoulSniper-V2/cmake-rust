project(second C)
set(CMAKE_BUILD_TYPE "RelWithDebInfo")
add_executable(second second.cpp helper.c)
target_link_libraries(second PUBLIC old)
