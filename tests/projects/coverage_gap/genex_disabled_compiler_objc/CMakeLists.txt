cmake_minimum_required(VERSION 3.20)
project(GenexDisabledOBJC C)
add_executable(app main.c)
target_compile_options(app PRIVATE
  "$<OBJC_COMPILER_ID:>"
  "$<OBJC_COMPILER_VERSION:>"
  "$<OBJC_COMPILER_FRONTEND_VARIANT:>")
