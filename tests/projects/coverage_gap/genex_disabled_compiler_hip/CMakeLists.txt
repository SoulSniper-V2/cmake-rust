cmake_minimum_required(VERSION 3.20)
project(GenexDisabledHIP C)
add_executable(app main.c)
target_compile_options(app PRIVATE
  "$<HIP_COMPILER_ID:>"
  "$<HIP_COMPILER_VERSION:>"
  "$<HIP_COMPILER_FRONTEND_VARIANT:>")
