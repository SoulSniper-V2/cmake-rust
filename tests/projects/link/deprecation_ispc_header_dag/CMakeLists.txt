cmake_minimum_required(VERSION 3.20)
project(deprecation_ispc_header_dag C)
# GetIncludeDirectories, for every target that compiles sources (ISPC
# enabled or not), runs AddLangSpecificImplicitIncludeDirectories for
# ISPC: its compile-use link implementation and the ISPC_HEADER_DIRECTORY
# DAG checker, whose constructor builds the custom transitive property map
# (both link implementation closures). With the File API's configuration
# "" differing from the directory's Debug, that is a fresh link
# implementation of "obj" and so another deprecation warning.
add_subdirectory(sub)
add_subdirectory(dep)
