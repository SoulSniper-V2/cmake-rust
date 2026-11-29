cmake_minimum_required(VERSION 4.1)
project(fspkg C)
add_library(fs STATIC fs.c)
target_sources(fs PUBLIC FILE_SET HEADERS BASE_DIRS inc FILES inc/fs/api.h)
target_sources(fs PRIVATE FILE_SET private TYPE HEADERS BASE_DIRS inc FILES inc/fs/private.h)
add_library(iface INTERFACE)
target_sources(iface INTERFACE FILE_SET HEADERS BASE_DIRS iinc FILES iinc/i.h)
target_link_libraries(fs PUBLIC iface)
install(TARGETS fs iface EXPORT fe
  ARCHIVE DESTINATION lib
  FILE_SET HEADERS DESTINATION include COMPONENT dev
  FILE_SET private DESTINATION include/private COMPONENT dev
  INCLUDES DESTINATION include)
install(EXPORT fe FILE fsTargets.cmake NAMESPACE fs:: DESTINATION lib/cmake/fs)
export(EXPORT fe FILE ${CMAKE_BINARY_DIR}/fsTargets.cmake NAMESPACE fs::)
file(WRITE ${CMAKE_BINARY_DIR}/fsConfig.cmake "include("\${CMAKE_CURRENT_LIST_DIR}/fsTargets.cmake")
")
install(FILES ${CMAKE_BINARY_DIR}/fsConfig.cmake DESTINATION lib/cmake/fs)
