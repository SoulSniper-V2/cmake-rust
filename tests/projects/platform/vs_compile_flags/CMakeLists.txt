cmake_minimum_required(VERSION 3.29)
project(VsCompileFlags C CXX)

add_compile_definitions(DIR_DEF=3)
if(MSVC)
  add_definitions(/wd4996)
  add_compile_options(/wd4505)
endif()

add_library(cutil STATIC cutil.c)
target_include_directories(cutil PUBLIC "${CMAKE_CURRENT_SOURCE_DIR}/inc")
target_compile_definitions(cutil PUBLIC ZED_PUBLIC=1 ALPHA_PUBLIC=2)
if(MSVC)
  target_compile_options(cutil PRIVATE /W4 /std:c17 /bigobj)
endif()

add_executable(app main.cxx)
target_link_libraries(app PRIVATE cutil)
target_include_directories(app PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}/app inc")
target_include_directories(app SYSTEM PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}/sys inc")
target_compile_definitions(app PRIVATE
  ZED_DEF=1
  ALPHA_DEF=2
  QUOTED_DEF=\"yes\"
  $<$<CONFIG:Debug>:DEBUG_ONLY>
)
if(MSVC)
  target_compile_options(app PRIVATE /W4 /wd4100 /Zc:wchar_t /permissive- /std:c++17 /bigobj)
  set_target_properties(app PROPERTIES MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>")
endif()
