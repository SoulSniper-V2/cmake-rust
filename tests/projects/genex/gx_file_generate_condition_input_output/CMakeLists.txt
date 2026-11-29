cmake_minimum_required(VERSION 4.1)
project(x NONE)
file(WRITE ${CMAKE_CURRENT_SOURCE_DIR}/input.txt "input-body
")
file(GENERATE OUTPUT yes-$<CONFIG>.txt INPUT ${CMAKE_CURRENT_SOURCE_DIR}/input.txt CONDITION "$<PLATFORM_ID:Linux>")
file(GENERATE OUTPUT no-$<CONFIG>.txt CONTENT "never
" CONDITION 0)
file(GENERATE OUTPUT path-$<PLATFORM_ID>-$<CONFIG>.txt CONTENT "path-output
")
