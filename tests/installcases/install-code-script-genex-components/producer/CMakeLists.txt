cmake_minimum_required(VERSION 4.1)
project(installscripts C)
add_executable(tool main.c)
install(TARGETS tool RUNTIME DESTINATION bin COMPONENT run)
install(FILES assets/keep.txt assets/skip.tmp assets/sub/nested.cfg DESTINATION share/manual COMPONENT data)
install(DIRECTORY assets/ DESTINATION share/assets COMPONENT data
  USE_SOURCE_PERMISSIONS FILES_MATCHING PATTERN "*.txt" PATTERN "*.cfg" PERMISSIONS OWNER_READ OWNER_WRITE)
install(SCRIPT hook.cmake COMPONENT hooks)
install(CODE "message(STATUS "code cfg=${CMAKE_INSTALL_CONFIG_NAME} target=$<TARGET_FILE_NAME:tool> prefix=$<INSTALL_PREFIX>")" COMPONENT hooks)
