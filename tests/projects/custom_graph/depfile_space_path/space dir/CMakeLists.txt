file(MAKE_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/out dir")
add_custom_command(OUTPUT "out dir/out file.txt"
  COMMAND ${CMAKE_COMMAND} "-DDEP=${CMAKE_CURRENT_SOURCE_DIR}/hidden dep.in" -DMARK=space -P ${CMAKE_CURRENT_SOURCE_DIR}/write_depfile.cmake
  DEPFILE "out dir/dep file.d"
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_command(OUTPUT stamp.txt
  COMMAND ${CMAKE_COMMAND} -E copy "out dir/out file.txt" stamp.txt
  DEPENDS "out dir/out file.txt"
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_target(space_driver ALL DEPENDS stamp.txt)
