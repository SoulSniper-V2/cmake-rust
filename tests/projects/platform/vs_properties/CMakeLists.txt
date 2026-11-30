cmake_minimum_required(VERSION 4.1)
project(VsProperties C)

add_executable(app main.c)
set_target_properties(app PROPERTIES
  PROJECT_LABEL "labeled-app"
  VS_DEBUGGER_WORKING_DIRECTORY "${CMAKE_CURRENT_SOURCE_DIR}/work-$<CONFIG>"
  VS_DEBUGGER_ENVIRONMENT "VS_PROP_CONFIG=$<CONFIG>"
  VS_DEBUGGER_COMMAND "${CMAKE_CURRENT_SOURCE_DIR}/debug-helper-$<CONFIG>.exe"
  VS_DEBUGGER_COMMAND_ARGUMENTS "--config $<CONFIG>"
  VS_DPI_AWARE PerMonitor
  VS_USER_PROPS "${CMAKE_CURRENT_SOURCE_DIR}/missing-custom.props"
  VS_USE_DEBUG_LIBRARIES "$<CONFIG:Debug>"
  VS_GLOBAL_PROJECT_TYPES "{8BC9CEB8-8B4A-11D0-8D11-00A0C91BC942}"
  VS_GLOBAL_KEYWORD "CustomKeyword"
  VS_GLOBAL_ROOTNAMESPACE "Custom.Root"
  VS_GLOBAL_CustomOne "one"
  VS_GLOBAL_Zed "zed"
)

add_executable(nobatch main.c)
set_target_properties(nobatch PROPERTIES
  VS_NO_COMPILE_BATCHING ON
)
