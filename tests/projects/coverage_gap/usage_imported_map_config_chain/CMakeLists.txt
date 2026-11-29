cmake_minimum_required(VERSION 3.20)
project(Pusageimportedmapconfigchain C)

add_library(imp STATIC IMPORTED GLOBAL)
set_target_properties(imp PROPERTIES IMPORTED_CONFIGURATIONS RELWITHDEBINFO
  IMPORTED_LOCATION_RELWITHDEBINFO ${CMAKE_CURRENT_SOURCE_DIR}/libimp-rwdi.a
  MAP_IMPORTED_CONFIG_DEBUG "RELEASE;RELWITHDEBINFO")
add_executable(app main.c)
target_link_libraries(app PRIVATE imp)
