cmake_minimum_required(VERSION 3.20)
project(deprecation_unity_pch C)
# cmGlobalGenerator::AddAutomaticSources runs AddUnityBuild and
# AddPchDependencies for every target that can compile sources.  A unity
# build's AddSource clears the target's sources cache, so the following
# AddPchDependencies GetSourceFiles resolves (and diagnoses) the link
# implementation again; precompiled headers evaluate the same usage
# requirements, and the epoch ends with ClearSourcesCache and
# ClearLinkInterfaceCache on every target.
add_library(dep STATIC f.c)
set_property(TARGET dep PROPERTY DEPRECATION "dep is old")
add_executable(unity main.c)
set_property(TARGET unity PROPERTY UNITY_BUILD ON)
target_link_libraries(unity PRIVATE dep)
add_executable(pch main.c)
target_precompile_headers(pch PRIVATE pch.h)
target_link_libraries(pch PRIVATE dep)
add_library(reuse STATIC f.c)
set_property(TARGET reuse PROPERTY PRECOMPILE_HEADERS_REUSE_FROM pch)
target_link_libraries(reuse PRIVATE dep)
add_executable(plain main.c)
target_link_libraries(plain PRIVATE dep)
