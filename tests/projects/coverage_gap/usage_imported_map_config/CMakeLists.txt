cmake_minimum_required(VERSION 3.20)
project(Pusageimportedmapconfig C)

add_library(imp STATIC IMPORTED GLOBAL)
set_target_properties(imp PROPERTIES IMPORTED_CONFIGURATIONS RELEASE
  IMPORTED_LOCATION_RELEASE ${CMAKE_CURRENT_SOURCE_DIR}/libimp-release.a
  MAP_IMPORTED_CONFIG_DEBUG RELEASE
  INTERFACE_COMPILE_DEFINITIONS IMP_MAP)
add_executable(app main.c)
target_link_libraries(app PRIVATE imp)
