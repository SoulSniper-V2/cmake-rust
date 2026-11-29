cmake_minimum_required(VERSION 3.20)
project(Pusageimportedlinkinterface C)

add_library(dep STATIC IMPORTED GLOBAL)
set_target_properties(dep PROPERTIES IMPORTED_LOCATION ${CMAKE_CURRENT_SOURCE_DIR}/libdep.a)
add_library(imp STATIC IMPORTED GLOBAL)
set_target_properties(imp PROPERTIES IMPORTED_CONFIGURATIONS RELEASE
  IMPORTED_LOCATION_RELEASE ${CMAKE_CURRENT_SOURCE_DIR}/libimp-release.a
  IMPORTED_LINK_INTERFACE_LIBRARIES_RELEASE dep
  MAP_IMPORTED_CONFIG_DEBUG RELEASE)
add_executable(app main.c)
target_link_libraries(app PRIVATE imp)
