cmake_minimum_required(VERSION 3.28)
project(UnityConfigDefinesFileApi C)
# AddUnityBuild gives a unity source whose members differ per
# configuration the COMPILE_DEFINITIONS CMAKE_UNITY_CONFIG_<CONFIG>
# through cmSourceFile::SetProperty: a backtraced entry the File API
# reports in each configuration's compile groups.
add_library(s STATIC a.c $<$<CONFIG:Debug>:dbg.c> $<$<CONFIG:Release>:rel.c>)
set_target_properties(s PROPERTIES UNITY_BUILD ON)
target_precompile_headers(s PRIVATE $<$<CONFIG:Debug>:${CMAKE_CURRENT_SOURCE_DIR}/inc/h.h>)
