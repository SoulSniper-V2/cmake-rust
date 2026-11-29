cmake_minimum_required(VERSION 3.20)
project(GenexDisabledCUDA C)
add_executable(app main.c)
target_compile_options(app PRIVATE
  "$<CUDA_COMPILER_ID:>"
  "$<CUDA_COMPILER_VERSION:>"
  "$<CUDA_COMPILER_FRONTEND_VARIANT:>")
