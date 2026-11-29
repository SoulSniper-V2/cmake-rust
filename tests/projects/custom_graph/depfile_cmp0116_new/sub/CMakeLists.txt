add_custom_command(OUTPUT out.txt
  COMMAND ${CMAKE_COMMAND} -DOUT=out.txt -DDEPFILE=out.d -DDEP=${CMAKE_CURRENT_SOURCE_DIR}/hidden.dep -P ${CMAKE_CURRENT_SOURCE_DIR}/write_depfile.cmake
  DEPFILE out.d
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_command(OUTPUT stamp.txt
  COMMAND ${CMAKE_COMMAND} -E copy out.txt stamp.txt
  DEPENDS out.txt
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_target(depdrive ALL DEPENDS stamp.txt)
