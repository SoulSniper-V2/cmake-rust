cmake_minimum_required(VERSION 3.20)
project(deprecation_fileapi_codemodel C CXX)
# The File API codemodel is written after generation from the same
# generator targets, so it reuses their memoized target dependencies and
# per-configuration link information (cmGeneratorTarget::GetLinkInformation)
# instead of computing, and diagnosing, them again.  Its own new
# computations are diagnosed after "Generating done".
add_subdirectory(app)
add_library(objs OBJECT objs.cpp)
set_property(TARGET objs PROPERTY DEPRECATION "objs is old")
