cmake_minimum_required(VERSION 3.28)
project(ConfigDependentLinkLanguages C CXX)
# cmGeneratorTarget::LinkerLanguage is seeded into each configuration's
# link closure: once one configuration chose a linker language, the
# others keep it, even with no sources of their own or other languages.
add_library(o OBJECT $<$<CONFIG:Debug>:b.c>)
add_library(mixed SHARED $<$<CONFIG:Debug>:b.c> $<$<CONFIG:Release>:x.cpp>)
# Objects of an OBJECT library linked in one configuration only: the
# consumer's sources depend on the configuration through its link
# implementation.
add_library(objs OBJECT b.c)
add_executable(e main.c)
target_link_libraries(e PRIVATE $<$<CONFIG:Release>:objs>)
