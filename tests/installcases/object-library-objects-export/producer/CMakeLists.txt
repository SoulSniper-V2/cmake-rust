cmake_minimum_required(VERSION 4.1)
project(objpkg C)
add_library(obj OBJECT obj.c)
set_target_properties(obj PROPERTIES POSITION_INDEPENDENT_CODE ON)
add_library(sh SHARED sh.c)
target_link_libraries(sh PRIVATE obj)
install(TARGETS obj sh EXPORT oe
  OBJECTS DESTINATION obj/objects-$<CONFIG> COMPONENT objects
  LIBRARY DESTINATION lib
  ARCHIVE DESTINATION lib
  RUNTIME DESTINATION bin)
install(EXPORT oe FILE objTargets.cmake NAMESPACE ob:: DESTINATION lib/cmake/obj)
file(WRITE ${CMAKE_BINARY_DIR}/objConfig.cmake "include("\${CMAKE_CURRENT_LIST_DIR}/objTargets.cmake")
")
install(FILES ${CMAKE_BINARY_DIR}/objConfig.cmake DESTINATION lib/cmake/obj)
