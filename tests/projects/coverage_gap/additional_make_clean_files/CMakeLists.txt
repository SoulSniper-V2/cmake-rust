cmake_minimum_required(VERSION 3.20)
project(AdditionalClean LANGUAGES NONE)
file(WRITE "${CMAKE_CURRENT_BINARY_DIR}/extra.clean" x)
set_property(DIRECTORY APPEND PROPERTY ADDITIONAL_MAKE_CLEAN_FILES "${CMAKE_CURRENT_BINARY_DIR}/extra.clean")
