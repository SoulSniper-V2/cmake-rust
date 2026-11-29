cmake_minimum_required(VERSION 3.20)
project(GenexDisabledOBJCXX C)
add_executable(app main.c)
target_compile_options(app PRIVATE
  "$<OBJCXX_COMPILER_ID:>"
  "$<OBJCXX_COMPILER_VERSION:>"
  "$<OBJCXX_COMPILER_FRONTEND_VARIANT:>")
