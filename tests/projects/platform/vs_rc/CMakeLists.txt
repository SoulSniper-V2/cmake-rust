cmake_minimum_required(VERSION 4.1)
project(VsResources C)
if(WIN32)
  enable_language(RC)
endif()

add_executable(app main.c app.rc)
target_include_directories(app PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}/rcinc")
set_source_files_properties(app.rc PROPERTIES
  COMPILE_OPTIONS "/nologo"
  COMPILE_DEFINITIONS "RC_ONE=1"
  COMPILE_DEFINITIONS_DEBUG "RC_DEBUG=1"
  INCLUDE_DIRECTORIES "${CMAKE_CURRENT_SOURCE_DIR}/rcinc"
)
