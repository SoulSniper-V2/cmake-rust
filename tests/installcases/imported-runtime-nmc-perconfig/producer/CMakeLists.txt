cmake_minimum_required(VERSION 4.1)
project(imported_runtime_configs C)
file(COPY /usr/lib/x86_64-linux-gnu/libm.so.6 DESTINATION ${CMAKE_BINARY_DIR}/imported)
file(RENAME ${CMAKE_BINARY_DIR}/imported/libm.so.6 ${CMAKE_BINARY_DIR}/imported/libimp.so.1.2)
file(CREATE_LINK libimp.so.1.2 ${CMAKE_BINARY_DIR}/imported/libimp.so.1 SYMBOLIC)
file(COPY /usr/bin/env DESTINATION ${CMAKE_BINARY_DIR}/imported)
file(RENAME ${CMAKE_BINARY_DIR}/imported/env ${CMAKE_BINARY_DIR}/imported/tool-debug)
file(COPY_FILE /usr/bin/false ${CMAKE_BINARY_DIR}/imported/tool-release ONLY_IF_DIFFERENT)
add_library(impsh SHARED IMPORTED)
set_target_properties(impsh PROPERTIES
  IMPORTED_LOCATION_DEBUG ${CMAKE_BINARY_DIR}/imported/libimp.so.1.2
  IMPORTED_LOCATION_RELEASE ${CMAKE_BINARY_DIR}/imported/libimp.so.1.2
  IMPORTED_SONAME_DEBUG libimp.so.1
  IMPORTED_SONAME_RELEASE libimp.so.1)
add_executable(impexe IMPORTED)
set_target_properties(impexe PROPERTIES
  IMPORTED_LOCATION_DEBUG ${CMAKE_BINARY_DIR}/imported/tool-debug
  IMPORTED_LOCATION_RELEASE ${CMAKE_BINARY_DIR}/imported/tool-release)
install(IMPORTED_RUNTIME_ARTIFACTS impexe impsh
  RUNTIME DESTINATION bin COMPONENT run
  LIBRARY DESTINATION lib COMPONENT libs)
