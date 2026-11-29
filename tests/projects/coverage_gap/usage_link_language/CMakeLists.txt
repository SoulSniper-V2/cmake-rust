cmake_minimum_required(VERSION 3.20)
project(UsageLinkLang CCXX)

add_library(a STATIC a.c)
target_link_options(a INTERFACE $<$<LINK_LANGUAGE:C>:-Wl,--as-needed> $<$<LINK_LANGUAGE:CXX>:-Wl,--no-as-needed>)
add_executable(app main.c x.cpp)
target_link_libraries(app PRIVATE a)
