add_custom_command(OUTPUT generated_core.c
  COMMAND ${CMAKE_COMMAND} -E copy ${CMAKE_CURRENT_SOURCE_DIR}/core.in.c generated_core.c
  DEPENDS core.in.c
  WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
  VERBATIM)
add_library(wcore STATIC generated_core.c)
target_include_directories(wcore PUBLIC ${CMAKE_CURRENT_SOURCE_DIR})
