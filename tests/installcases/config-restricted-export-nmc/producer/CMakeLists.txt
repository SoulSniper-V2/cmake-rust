cmake_minimum_required(VERSION 4.1)
project(cfgexp C)
add_library(donly SHARED a.c)
add_library(always STATIC b.c)
install(TARGETS donly always EXPORT et
 CONFIGURATIONS Debug
 LIBRARY DESTINATION lib ARCHIVE DESTINATION lib RUNTIME DESTINATION bin INCLUDES DESTINATION include)
install(EXPORT et FILE cfgexpTargets.cmake NAMESPACE ce:: DESTINATION lib/cmake/cfgexp)
file(WRITE ${CMAKE_BINARY_DIR}/cfgexpConfig.cmake "include("\${CMAKE_CURRENT_LIST_DIR}/cfgexpTargets.cmake")
")
install(FILES ${CMAKE_BINARY_DIR}/cfgexpConfig.cmake DESTINATION lib/cmake/cfgexp)
install(FILES a.h DESTINATION include)
