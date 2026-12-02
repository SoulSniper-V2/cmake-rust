cmake_minimum_required(VERSION 4.1)
project(x C)
add_subdirectory(sub)
# Although this command executes after add_subdirectory, the top directory's
# local generator precedes subdirectory local generators during generation.
file(GENERATE OUTPUT root-$<CONFIG>.txt CONTENT "$<PATH:NOT_AN_OPTION,a>
")
