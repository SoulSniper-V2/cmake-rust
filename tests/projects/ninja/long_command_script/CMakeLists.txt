cmake_minimum_required(VERSION 3.20)
project(long_command_script NONE)

# Commands too long for one command line are written to a script.
string(REPEAT "0123456789" 400 text)
set(commands)
foreach(index RANGE 1 20)
  list(APPEND commands COMMAND "${CMAKE_COMMAND}" -E echo "$$line ${index} ${text}")
endforeach()
add_custom_command(OUTPUT long.txt
  ${commands}
  COMMAND "${CMAKE_COMMAND}" -E touch long.txt
  VERBATIM)
add_custom_target(long ALL DEPENDS long.txt)
add_custom_target(long_target ${commands} VERBATIM)
