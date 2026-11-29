cmake_minimum_required(VERSION 4.1)
project(target_events_exe C)
add_executable(app main.c)
add_custom_command(TARGET app PRE_BUILD
  COMMAND ${{CMAKE_COMMAND}} -DLOG=events.log -DSTAGE=pre-build -P ${{CMAKE_CURRENT_SOURCE_DIR}}/append_log.cmake
  BYPRODUCTS pre-build.stamp
  WORKING_DIRECTORY ${{CMAKE_CURRENT_BINARY_DIR}}
  VERBATIM)
add_custom_command(TARGET app PRE_LINK
  COMMAND ${{CMAKE_COMMAND}} -DLOG=events.log -DSTAGE=pre-link -P ${{CMAKE_CURRENT_SOURCE_DIR}}/append_log.cmake
  BYPRODUCTS pre-link.stamp
  WORKING_DIRECTORY ${{CMAKE_CURRENT_BINARY_DIR}}
  VERBATIM)
add_custom_command(TARGET app POST_BUILD
  COMMAND ${{CMAKE_COMMAND}} -DLOG=events.log -DSTAGE=post-build -P ${{CMAKE_CURRENT_SOURCE_DIR}}/append_log.cmake
  COMMAND ${{CMAKE_COMMAND}} -E touch post.stamp
  BYPRODUCTS events.log post.stamp
  WORKING_DIRECTORY ${{CMAKE_CURRENT_BINARY_DIR}}
  VERBATIM)
