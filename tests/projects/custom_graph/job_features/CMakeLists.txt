cmake_minimum_required(VERSION 4.1)
project(job_features NONE)
set_property(GLOBAL PROPERTY JOB_POOLS custom_pool=2)
add_custom_command(OUTPUT pooled.txt
  COMMAND ${CMAKE_COMMAND} -E copy ${CMAKE_CURRENT_SOURCE_DIR}/input.txt pooled.txt
  DEPENDS input.txt
  JOB_POOL custom_pool
  JOB_SERVER_AWARE ON
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_command(OUTPUT terminal.txt
  COMMAND ${CMAKE_COMMAND} -E copy ${CMAKE_CURRENT_SOURCE_DIR}/input.txt terminal.txt
  DEPENDS pooled.txt
  USES_TERMINAL
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_target(pooldriver ALL DEPENDS terminal.txt
  COMMAND ${CMAKE_COMMAND} -E echo pooldriver
  JOB_POOL custom_pool
  JOB_SERVER_AWARE ON
  VERBATIM)
