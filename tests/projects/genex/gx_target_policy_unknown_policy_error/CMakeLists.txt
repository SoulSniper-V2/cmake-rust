cmake_minimum_required(VERSION 4.1)
project(x C)
add_executable(app main.c)
target_compile_definitions(app PRIVATE "$<TARGET_POLICY:CMP9999>")
