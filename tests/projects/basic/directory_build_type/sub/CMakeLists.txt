add_executable(tool tool.c)
add_executable(base_tool ALIAS tool)
target_link_libraries(tool PRIVATE base $<$<CONFIG:Debug>:debug_only>)
target_compile_definitions(tool PRIVATE "TOOL_CONFIG=$<CONFIG>" $<$<CONFIG:Debug>:TOOL_DEBUG>)
add_custom_command(OUTPUT stamp.txt COMMAND ${CMAKE_COMMAND} -E echo "$<CONFIG>" > stamp.txt)
add_custom_target(stamp ALL DEPENDS stamp.txt)
file(GENERATE OUTPUT "config-$<CONFIG>.txt" CONTENT "$<CONFIG>\n")
add_test(NAME sub COMMAND tool "$<CONFIG>")
install(TARGETS tool DESTINATION bin)
# The directory's own build type, set after its targets are defined: the
# final definition is what generation reads.
if(NOT CMAKE_BUILD_TYPE)
  set(CMAKE_BUILD_TYPE Debug)
endif()
