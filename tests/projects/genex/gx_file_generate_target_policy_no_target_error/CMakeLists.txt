cmake_minimum_required(VERSION 4.1)
project(x C)
file(GENERATE OUTPUT bad-$<CONFIG>.txt CONTENT "$<TARGET_POLICY:CMP0131>
")
