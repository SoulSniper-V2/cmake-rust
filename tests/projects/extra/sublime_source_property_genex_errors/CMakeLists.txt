cmake_minimum_required(VERSION 3.28)
project(P C)
# Each evaluation of a source property reports its generator expression
# errors: once per object for the Ninja and Makefile generators (in their
# own order), and again for every Sublime Text AppendTarget call.
add_library(a STATIC a.c b.c)
target_compile_options(a PRIVATE $<BADOPT:x>)
target_compile_definitions(a PRIVATE $<BADDEF:x>)
target_include_directories(a PRIVATE $<BADINC:x>)
set_source_files_properties(a.c PROPERTIES COMPILE_FLAGS "$<BADSF:x>" COMPILE_OPTIONS "$<BADSO:x>" COMPILE_DEFINITIONS "$<BADSD:x>" INCLUDE_DIRECTORIES "$<BADSI:x>")
