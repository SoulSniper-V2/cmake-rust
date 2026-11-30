cmake_minimum_required(VERSION 4.1)
cmake_policy(SET CMP0091 OLD)
cmake_policy(SET CMP0141 OLD)
project(VsMsvcPolicyOld C)

add_executable(app main.c)
set_target_properties(app PROPERTIES
  MSVC_RUNTIME_LIBRARY MultiThreaded
  MSVC_DEBUG_INFORMATION_FORMAT Embedded
)
