cmake_minimum_required(VERSION 3.20)
project(Pusageimportedinterfaceprops C)

add_library(imp STATIC IMPORTED GLOBAL)
set_target_properties(imp PROPERTIES IMPORTED_LOCATION ${CMAKE_CURRENT_SOURCE_DIR}/libimp.a
  INTERFACE_COMPILE_DEFINITIONS IMP_DEF
  INTERFACE_COMPILE_OPTIONS -DIMP_OPT
  INTERFACE_INCLUDE_DIRECTORIES ${CMAKE_CURRENT_SOURCE_DIR}
  INTERFACE_LINK_OPTIONS -Wl,--as-needed)
add_executable(app main.c)
target_link_libraries(app PRIVATE imp)
