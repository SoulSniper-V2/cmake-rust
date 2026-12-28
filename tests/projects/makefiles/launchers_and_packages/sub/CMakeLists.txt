add_library(ruled STATIC ../main.c)
set_property(TARGET ruled PROPERTY RULE_LAUNCH_COMPILE "\"${CMAKE_COMMAND}\" -E env --")
add_custom_command(OUTPUT here.txt COMMAND ${CMAKE_CURRENT_BINARY_DIR}/tool COMMAND ${CMAKE_COMMAND} -E touch here.txt)
add_custom_target(run DEPENDS here.txt)
