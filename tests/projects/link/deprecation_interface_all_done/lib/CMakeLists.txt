add_custom_command(OUTPUT ${CMAKE_CURRENT_BINARY_DIR}/lib_gen.c
  COMMAND ${CMAKE_COMMAND} -E echo "int lib_gen(void) { return 0; }" > ${CMAKE_CURRENT_BINARY_DIR}/lib_gen.c
  VERBATIM)
add_library(lib STATIC lib.c ${CMAKE_CURRENT_BINARY_DIR}/lib_gen.c)
target_link_libraries(lib PUBLIC dep)
add_custom_command(TARGET lib POST_BUILD COMMAND ${CMAKE_COMMAND} -E echo "$<TARGET_FILE:lib>" VERBATIM)
set_property(TARGET lib PROPERTY DEPRECATION "lib is old")
