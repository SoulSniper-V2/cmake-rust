add_custom_command(OUTPUT ${CMAKE_CURRENT_BINARY_DIR}/subdir/../inc/generated.h
  COMMAND ${CMAKE_COMMAND} -E make_directory ${CMAKE_CURRENT_BINARY_DIR}/inc
  COMMAND ${CMAKE_COMMAND} -E copy ${CMAKE_CURRENT_SOURCE_DIR}/header.in ${CMAKE_CURRENT_BINARY_DIR}/inc/generated.h
  DEPENDS ${CMAKE_CURRENT_SOURCE_DIR}/header.in
  VERBATIM)
