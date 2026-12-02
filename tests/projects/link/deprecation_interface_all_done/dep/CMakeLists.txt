add_custom_command(OUTPUT ${CMAKE_CURRENT_BINARY_DIR}/dep_gen.c
  COMMAND ${CMAKE_COMMAND} -E echo "int dep_gen(void) { return 0; }" > ${CMAKE_CURRENT_BINARY_DIR}/dep_gen.c
  VERBATIM)
add_library(dep STATIC dep.c ${CMAKE_CURRENT_BINARY_DIR}/dep_gen.c)
target_link_libraries(dep PUBLIC lib)
set(CMAKE_BUILD_TYPE "RelWithDebInfo")
