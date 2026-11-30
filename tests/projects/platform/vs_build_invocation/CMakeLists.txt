cmake_minimum_required(VERSION 4.1)
project(VsBuildInvocation C)
enable_testing()

add_library(helper STATIC helper.c)
add_executable(app main.c)
target_link_libraries(app PRIVATE helper)
add_test(NAME app_runs COMMAND app)
