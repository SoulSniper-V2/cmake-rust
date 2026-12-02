add_custom_command(OUTPUT ${CMAKE_CURRENT_BINARY_DIR}/lib_gen.c
  COMMAND ${CMAKE_COMMAND} -E echo "int lib_gen(void) { return 2; }" > lib_gen.c
  VERBATIM)
add_library(lib STATIC lib.cpp ${CMAKE_CURRENT_BINARY_DIR}/lib_gen.c)
target_link_libraries(lib PRIVATE $<$<COMPILE_FEATURES:c_std_11>:objects>)
target_link_libraries(lib PUBLIC dep)
