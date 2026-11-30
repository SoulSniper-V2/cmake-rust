cmake_minimum_required(VERSION 4.1)
project(VsImportedConfigs C)

add_library(real STATIC real.c)
add_library(imp STATIC IMPORTED)
set_target_properties(imp PROPERTIES
  IMPORTED_LOCATION_DEBUG "${CMAKE_BINARY_DIR}/Debug/real.lib"
  IMPORTED_LOCATION_RELEASE "${CMAKE_BINARY_DIR}/Release/real.lib"
  IMPORTED_LOCATION_MINSIZEREL "${CMAKE_BINARY_DIR}/MinSizeRel/real.lib"
  IMPORTED_LOCATION_RELWITHDEBINFO "${CMAKE_BINARY_DIR}/RelWithDebInfo/real.lib"
)
add_executable(app main.c)
target_link_libraries(app PRIVATE imp)
add_dependencies(app real)
