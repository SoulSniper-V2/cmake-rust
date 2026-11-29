cmake_minimum_required(VERSION 4.1)
project(x C)
add_executable(app main.c)
target_compile_options(app PRIVATE "$<HOST_LINK:-DNOPE>")
