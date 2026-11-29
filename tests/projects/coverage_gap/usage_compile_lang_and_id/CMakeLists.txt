cmake_minimum_required(VERSION 3.20)
project(UsageLangId CCXX)

add_library(a STATIC a.c)
target_compile_options(a INTERFACE $<$<COMPILE_LANG_AND_ID:C,GNU>:-DGNU_C> $<$<COMPILE_LANG_AND_ID:CXX,GNU>:-DGNU_CXX>)
target_compile_definitions(a INTERFACE $<$<COMPILE_LANGUAGE:C>:C_LANG> $<$<COMPILE_LANGUAGE:CXX>:CXX_LANG>)
add_executable(app main.c x.cpp)
target_link_libraries(app PRIVATE a)
