cmake_minimum_required(VERSION 4.1)
project(nmc_utility_byproducts NONE)
set(CMAKE_CONFIGURATION_TYPES Debug Release)
add_custom_target(utility ALL
  COMMAND ${CMAKE_COMMAND} -E copy input.txt ub-$<CONFIG>.txt
  BYPRODUCTS ub-$<CONFIG>.txt
  DEPENDS input.txt
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_custom_target(nonunique
  COMMAND ${CMAKE_COMMAND} -E copy input.txt fixed.txt
  BYPRODUCTS $<1:fixed.txt>
  DEPENDS input.txt
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
