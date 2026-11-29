cmake_minimum_required(VERSION 4.1)
project(target_events_utility NONE)
add_custom_target(worker
  COMMAND ${CMAKE_COMMAND} -DLOG=utility.log -DSTAGE=body -P ${CMAKE_CURRENT_SOURCE_DIR}/append_log.cmake
  BYPRODUCTS body.stamp
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_command(TARGET worker PRE_BUILD
  COMMAND ${CMAKE_COMMAND} -DLOG=utility.log -DSTAGE=pre -P ${CMAKE_CURRENT_SOURCE_DIR}/append_log.cmake
  BYPRODUCTS pre.stamp
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_command(TARGET worker POST_BUILD
  COMMAND ${CMAKE_COMMAND} -DLOG=utility.log -DSTAGE=post -P ${CMAKE_CURRENT_SOURCE_DIR}/append_log.cmake
  COMMAND ${CMAKE_COMMAND} -E touch utility.log
  BYPRODUCTS utility.log post.stamp
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_target(allworker ALL)
add_dependencies(allworker worker)
