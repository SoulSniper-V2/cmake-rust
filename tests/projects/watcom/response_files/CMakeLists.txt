cmake_minimum_required(VERSION 4.1)
project(watcom_response C)
# Force both object-list and library-list response files.  The source names
# are intentionally long so the response-file contents exercise the same
# quoting path as normal object lists.
set(CMAKE_C_USE_RESPONSE_FILE_FOR_OBJECTS 1)
set(CMAKE_C_USE_RESPONSE_FILE_FOR_LIBRARIES 1)
add_library(resp STATIC
  source_with_a_deliberately_long_name_01.c
  source_with_a_deliberately_long_name_02.c
  source_with_a_deliberately_long_name_03.c
  source_with_a_deliberately_long_name_04.c
  source_with_a_deliberately_long_name_05.c
  source_with_a_deliberately_long_name_06.c
  source_with_a_deliberately_long_name_07.c
  source_with_a_deliberately_long_name_08.c)
add_executable(respapp main.c)
target_link_libraries(respapp PRIVATE resp)
