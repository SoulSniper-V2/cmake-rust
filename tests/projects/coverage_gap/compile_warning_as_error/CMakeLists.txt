cmake_minimum_required(VERSION 3.20)
project(WarnError C)
set(CMAKE_COMPILE_WARNING_AS_ERROR ON)
add_executable(app main.c)
