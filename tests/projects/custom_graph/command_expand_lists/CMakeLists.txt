cmake_minimum_required(VERSION 4.1)
project(command_expand_lists NONE)
set(items "one;two words;three")
add_custom_command(OUTPUT expand.txt
  COMMAND ${CMAKE_COMMAND} -DOUT=expand.txt -P ${CMAKE_CURRENT_SOURCE_DIR}/write_args.cmake BEGIN ${items} "literal;list" "$<1:alpha;beta>"
  DEPENDS input.txt
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  COMMAND_EXPAND_LISTS VERBATIM)
add_custom_target(expand ALL DEPENDS expand.txt)
