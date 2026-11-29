cmake_minimum_required(VERSION 4.1)
project(imported_runtime C)
file(COPY /usr/bin/env DESTINATION ${CMAKE_BINARY_DIR}/imported)
file(COPY /usr/lib/x86_64-linux-gnu/libm.so.6 DESTINATION ${CMAKE_BINARY_DIR}/imported)
add_executable(impexe IMPORTED)
set_target_properties(impexe PROPERTIES IMPORTED_LOCATION ${CMAKE_BINARY_DIR}/imported/env)
add_library(impsh SHARED IMPORTED)
set_target_properties(impsh PROPERTIES IMPORTED_LOCATION ${CMAKE_BINARY_DIR}/imported/libm.so.6)
add_library(impmod MODULE IMPORTED)
set_target_properties(impmod PROPERTIES IMPORTED_LOCATION ${CMAKE_BINARY_DIR}/imported/libm.so.6)
install(IMPORTED_RUNTIME_ARTIFACTS impexe impsh impmod RUNTIME_DEPENDENCY_SET rdeps
  RUNTIME DESTINATION bin COMPONENT run PERMISSIONS OWNER_READ OWNER_EXECUTE GROUP_READ GROUP_EXECUTE WORLD_READ WORLD_EXECUTE
  LIBRARY DESTINATION lib COMPONENT libs)
install(RUNTIME_DEPENDENCY_SET rdeps
  PRE_EXCLUDE_REGEXES "^libc\." "^ld-linux" "^libm\."
  LIBRARY DESTINATION lib/deps COMPONENT deps
  RUNTIME DESTINATION bin/deps)
