# Pre-build, pre-link and post-build commands of targets in a subdirectory:
# each custom command changes into its own working directory relative to the
# top binary directory, while COMMENT echoes and link commands do not share it.
add_library(shr SHARED a.c)
set_target_properties(shr PROPERTIES VERSION 1.0 SOVERSION 1)
add_custom_command(TARGET shr PRE_BUILD COMMAND ${CMAKE_COMMAND} -E echo pre COMMENT "pre comment")
add_custom_command(TARGET shr PRE_LINK COMMAND ${CMAKE_COMMAND} -E echo prelink
  WORKING_DIRECTORY ${CMAKE_BINARY_DIR} COMMENT "prelink comment")
add_custom_command(TARGET shr POST_BUILD COMMAND ${CMAKE_COMMAND} -E echo post
  COMMAND ${CMAKE_COMMAND} -E echo post2 COMMENT "post comment")
add_custom_command(TARGET shr POST_BUILD COMMAND ${CMAKE_COMMAND} -E echo wd
  WORKING_DIRECTORY ${CMAKE_BINARY_DIR} COMMENT "wd comment")
add_library(sta STATIC a.c)
add_custom_command(TARGET sta POST_BUILD COMMAND ${CMAKE_COMMAND} -E echo spost COMMENT "spost comment")
add_executable(exe main.c)
set_target_properties(exe PROPERTIES VERSION 2)
add_custom_command(TARGET exe POST_BUILD COMMAND ${CMAKE_COMMAND} -E echo epost COMMENT "epost comment")
add_custom_target(util COMMAND ${CMAKE_COMMAND} -E echo u)
add_custom_command(TARGET util PRE_BUILD COMMAND ${CMAKE_COMMAND} -E echo upre COMMENT "upre comment")
add_custom_command(TARGET util POST_BUILD COMMAND ${CMAKE_COMMAND} -E echo upost
  WORKING_DIRECTORY ${CMAKE_BINARY_DIR} COMMENT "upost comment")
