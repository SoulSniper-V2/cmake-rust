add_custom_command(OUTPUT useb.stamp
  COMMAND ${CMAKE_COMMAND} -E copy ${CMAKE_BINARY_DIR}/gen/second.txt useb.stamp
  DEPENDS ${CMAKE_BINARY_DIR}/gen/second.txt ${CMAKE_BINARY_DIR}/gen/bp.txt
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_target(useb ALL DEPENDS useb.stamp)
