cmake_minimum_required(VERSION 4.1)
project(x C)
add_custom_command(OUTPUT out-$<CONFIG>.txt COMMAND ${CMAKE_COMMAND} -E echo "cfg=$<CONFIG>" > out-$<CONFIG>.txt VERBATIM)
add_custom_target(gen ALL DEPENDS out-$<CONFIG>.txt)
