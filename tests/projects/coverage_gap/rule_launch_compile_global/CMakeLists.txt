cmake_minimum_required(VERSION 3.20)
project(RuleLaunchCompile C)
set_property(GLOBAL PROPERTY RULE_LAUNCH_COMPILE "/usr/bin/env")
add_executable(app main.c)
