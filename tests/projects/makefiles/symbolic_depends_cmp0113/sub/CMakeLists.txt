# CMP0113 NEW: a custom command depending on a SYMBOLIC output gets a dummy
# phony rule for that input, as ExternalProject BUILD_ALWAYS steps do.
add_custom_command(OUTPUT ${CMAKE_CURRENT_BINARY_DIR}/always
  COMMAND ${CMAKE_COMMAND} -E echo always)
set_property(SOURCE ${CMAKE_CURRENT_BINARY_DIR}/always PROPERTY SYMBOLIC 1)
add_custom_command(OUTPUT ${CMAKE_CURRENT_BINARY_DIR}/after.txt
  COMMAND ${CMAKE_COMMAND} -E touch ${CMAKE_CURRENT_BINARY_DIR}/after.txt
  DEPENDS ${CMAKE_CURRENT_BINARY_DIR}/always)
add_custom_target(producer ALL DEPENDS ${CMAKE_CURRENT_BINARY_DIR}/after.txt)

cmake_policy(SET CMP0113 OLD)
add_custom_command(OUTPUT ${CMAKE_CURRENT_BINARY_DIR}/old.txt
  COMMAND ${CMAKE_COMMAND} -E touch ${CMAKE_CURRENT_BINARY_DIR}/old.txt
  DEPENDS ${CMAKE_CURRENT_BINARY_DIR}/always)
add_custom_target(old_policy ALL DEPENDS ${CMAKE_CURRENT_BINARY_DIR}/old.txt)
cmake_policy(SET CMP0113 NEW)

include(ExternalProject)
ExternalProject_Add(ext
  SOURCE_DIR ${CMAKE_CURRENT_SOURCE_DIR}/../ext
  CONFIGURE_COMMAND ""
  BUILD_COMMAND ${CMAKE_COMMAND} -E echo building
  INSTALL_COMMAND ""
  BUILD_ALWAYS 1
  STEP_TARGETS build)
