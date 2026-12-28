cmake_minimum_required(VERSION 4.1)
project(LaunchersAndPackages C)
# The compile database has the plain compiler command, and the package targets
# run below the launcher in the top directory.
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)
set(CMAKE_C_COMPILER_LAUNCHER "${CMAKE_COMMAND}" -E env)
set_property(GLOBAL PROPERTY RULE_LAUNCH_CUSTOM "\"${CMAKE_COMMAND}\" -E env --")
add_executable(app main.c)
add_subdirectory(sub)
include(CPack)
