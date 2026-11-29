cmake_minimum_required(VERSION 4.1)
project(x C)
set(HELPER "int helper(void){return -2;}\n")
try_compile(OK
  SOURCES ${CMAKE_CURRENT_SOURCE_DIR}/main.c
  SOURCE_FROM_VAR helper.c HELPER
  SOURCE_FROM_FILE copied.c ${CMAKE_CURRENT_SOURCE_DIR}/fileval.c
  SOURCE_FROM_CONTENT extra.c "int extra(void){return 0;}\n"
  OUTPUT_VARIABLE out)
message(STATUS "ok=${OK}")
if(NOT OK)
 message(STATUS "out=[${out}]")
endif()
