add_custom_command(OUTPUT usea.stamp
  COMMAND ${CMAKE_COMMAND} -E copy ${CMAKE_BINARY_DIR}/gen/out.txt usea.stamp
  DEPENDS ${CMAKE_BINARY_DIR}/gen/out.txt
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_target(usea ALL DEPENDS usea.stamp)
