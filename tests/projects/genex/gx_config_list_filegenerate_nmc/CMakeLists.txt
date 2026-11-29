cmake_minimum_required(VERSION 4.1)
project(x NONE)
file(GENERATE OUTPUT cfg-$<CONFIG>.txt CONTENT "config=$<CONFIG> multi=$<CONFIG:Debug,Release> lower=$<CONFIG:debug> single=$<CONFIG:MinSizeRel>
")
