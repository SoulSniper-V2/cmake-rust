cmake_minimum_required(VERSION 4.1)
project(configure_file_inputs NONE)
# Regenerating during the build keeps the extra generator: the cached
# CMAKE_GENERATOR and CMAKE_EXTRA_GENERATOR name it together.
set(VALUE alpha)
configure_file(config.in configured.txt @ONLY)
file(GENERATE OUTPUT generated-input.txt CONTENT "generated alpha\n")
add_custom_command(OUTPUT combined.txt
  COMMAND ${CMAKE_COMMAND} -DOUT=combined.txt -DA=configured.txt -DB=generated-input.txt -P ${CMAKE_CURRENT_SOURCE_DIR}/combine.cmake
  DEPENDS configured.txt generated-input.txt
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_target(combine ALL DEPENDS combined.txt)
