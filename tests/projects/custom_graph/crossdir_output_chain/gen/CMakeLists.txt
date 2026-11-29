add_custom_command(
  OUTPUT ${CMAKE_CURRENT_BINARY_DIR}/out.txt ${CMAKE_CURRENT_BINARY_DIR}/second.txt
  COMMAND ${CMAKE_COMMAND} -E copy input.txt out.txt
  COMMAND ${CMAKE_COMMAND} -E copy input.txt second.txt
  COMMAND ${CMAKE_COMMAND} -E touch bp.txt
  MAIN_DEPENDENCY ${CMAKE_CURRENT_SOURCE_DIR}/input.txt
  DEPENDS ${CMAKE_CURRENT_SOURCE_DIR}/extra.dep
  BYPRODUCTS ${CMAKE_CURRENT_BINARY_DIR}/bp.txt
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  COMMENT "generating cross-directory outputs"
  VERBATIM)
add_custom_target(genfiles DEPENDS out.txt second.txt)
