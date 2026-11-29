add_custom_command(OUTPUT out.txt
  COMMAND forwarder ${CMAKE_CURRENT_BINARY_DIR}/out.txt ${CMAKE_CURRENT_SOURCE_DIR}/input.txt
  DEPENDS forwarder ${CMAKE_CURRENT_SOURCE_DIR}/input.txt
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_target(run_forwarder ALL DEPENDS out.txt)
