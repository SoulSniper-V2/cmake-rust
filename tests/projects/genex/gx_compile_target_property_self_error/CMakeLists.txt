cmake_minimum_required(VERSION 4.1)
project(x C)
add_executable(app main.c)
target_compile_options(app PRIVATE "$<TARGET_PROPERTY:app,COMPILE_OPTIONS>")
