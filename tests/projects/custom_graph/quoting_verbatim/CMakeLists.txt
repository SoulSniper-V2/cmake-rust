cmake_minimum_required(VERSION 4.1)
project(quoting_verbatim NONE)
add_custom_command(OUTPUT quoted.out
  COMMAND ${CMAKE_COMMAND} -DOUT=quoted.out -P ${CMAKE_CURRENT_SOURCE_DIR}/write_args.cmake BEGIN plain "with space" "semi\;colon" "dollar$sign" "single'quote" "double\"quote" "back`tick" "(parens)" "star*question?" "pipe|amp&" "angle<here>" "#hash" "percent%" "carat^" "tilde~" "@at" "plus+equals=" "comma,period."
  DEPENDS input.txt
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_target(quote ALL DEPENDS quoted.out)
