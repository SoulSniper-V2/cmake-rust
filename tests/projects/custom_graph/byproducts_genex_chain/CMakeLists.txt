cmake_minimum_required(VERSION 4.1)
project(byproducts_genex_chain NONE)
add_custom_command(OUTPUT main-$<CONFIG>.txt
  COMMAND ${CMAKE_COMMAND} -E copy input.txt main-$<CONFIG>.txt
  COMMAND ${CMAKE_COMMAND} -E copy input.txt bp-$<CONFIG>.txt
  COMMAND ${CMAKE_COMMAND} -E copy input.txt extra-$<CONFIG>.txt
  DEPENDS input.txt
  BYPRODUCTS bp-$<CONFIG>.txt $<1:extra-$<CONFIG>.txt>
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_command(OUTPUT consume.stamp
  COMMAND ${CMAKE_COMMAND} -E copy bp-$<CONFIG>.txt consume.stamp
  DEPENDS bp-$<CONFIG>.txt $<1:extra-$<CONFIG>.txt>
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_target(consume ALL DEPENDS consume.stamp)
