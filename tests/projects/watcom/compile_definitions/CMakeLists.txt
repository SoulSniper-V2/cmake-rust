cmake_minimum_required(VERSION 4.1)
project(watcom_definitions C)
# Open Watcom performs its own command-line parsing.  CMake therefore does
# not shell-quote the definition value, but it protects '$' from WMake by
# rendering it as '$$'.  This case locks in that generator-specific escaping.
add_executable(defapp main.c)
target_compile_definitions(defapp PRIVATE
  "PLAIN=1"
  "STR=\"a b\""
  "DOLLAR=$VALUE")
