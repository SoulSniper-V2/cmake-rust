cmake_minimum_required(VERSION 4.1)
project(compkg C)
set(CMAKE_INSTALL_DEFAULT_COMPONENT_NAME Core)
add_library(core STATIC core.c)
add_library(opt SHARED opt.c)
install(TARGETS core opt EXPORT ce
  ARCHIVE DESTINATION lib COMPONENT dev
  LIBRARY DESTINATION lib COMPONENT runtime EXCLUDE_FROM_ALL
  RUNTIME DESTINATION bin COMPONENT runtime
  INCLUDES DESTINATION include)
install(EXPORT ce FILE compTargets.cmake NAMESPACE cp:: DESTINATION lib/cmake/comp)
file(WRITE ${CMAKE_BINARY_DIR}/compConfig.cmake "include("\${CMAKE_CURRENT_LIST_DIR}/compTargets.cmake")
")
install(FILES ${CMAKE_BINARY_DIR}/compConfig.cmake DESTINATION lib/cmake/comp)
install(FILES core.h DESTINATION include COMPONENT dev)
