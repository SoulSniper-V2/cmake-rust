cmake_minimum_required(VERSION 4.1)
project(VsMsvcPolicies C)

add_executable(rt_default main.c)
add_executable(rt_if main.c)
set_target_properties(rt_if PROPERTIES
  MSVC_RUNTIME_LIBRARY "$<IF:$<CONFIG:Debug>,MultiThreadedDebug,MultiThreaded>"
)
add_executable(rt_genex main.c)
set_target_properties(rt_genex PROPERTIES
  MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>DLL"
)
add_executable(dbg_embed main.c)
set_target_properties(dbg_embed PROPERTIES
  MSVC_DEBUG_INFORMATION_FORMAT Embedded
)
add_executable(dbg_edit main.c)
set_target_properties(dbg_edit PROPERTIES
  MSVC_DEBUG_INFORMATION_FORMAT "$<IF:$<CONFIG:Debug>,EditAndContinue,ProgramDatabase>"
)
