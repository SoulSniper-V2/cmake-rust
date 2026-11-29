cmake_minimum_required(VERSION 4.1)
project(x NONE)
file(WRITE ${CMAKE_CURRENT_SOURCE_DIR}/input.txt "install-input
")
install(FILES "$<$<PLATFORM_ID:Linux>:${CMAKE_CURRENT_SOURCE_DIR}/input.txt>" DESTINATION "dest-$<CONFIG>/$<LOWER_CASE:Linux>")
install(CODE "message(STATUS [[code-$<CONFIG>-$<PLATFORM_ID>]])")
