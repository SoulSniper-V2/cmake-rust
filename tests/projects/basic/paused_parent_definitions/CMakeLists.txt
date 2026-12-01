cmake_minimum_required(VERSION 3.20)
project(paused_parent_definitions NONE)
# get_directory_property(DIRECTORY <ancestor> DEFINITION/VARIABLES) reads
# the ancestor's live cmMakefile definitions while it is paused in
# add_subdirectory, including PARENT_SCOPE changes made by the child and the
# function or block scopes active at the add_subdirectory call.
set(X 1)
function(add_from_function)
  set(F inner)
  add_subdirectory(sub)
endfunction()
add_from_function()
get_directory_property(v DIRECTORY sub DEFINITION X)
message(STATUS "top after: sub X=${v} own X=${X}")

set(C cachev CACHE STRING "")
set(C normal)
block()
  set(B blockv)
  add_subdirectory(block_sub)
endblock()
get_directory_property(r DIRECTORY block_sub DEFINITION NEWV)
message(STATUS "top: block_sub NEWV=${r}")
