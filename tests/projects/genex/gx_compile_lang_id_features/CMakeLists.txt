cmake_minimum_required(VERSION 4.1)
project(x C CXX)
add_executable(app main.c other.cxx)
target_compile_definitions(app PRIVATE "$<$<COMPILE_LANG_AND_ID:C,GNU>:C_GNU>" "$<$<COMPILE_LANG_AND_ID:CXX,GNU,Clang>:CXX_ID>" "$<$<COMPILE_FEATURES:c_std_11>:HAVE_C11>" "$<$<COMPILE_FEATURES:cxx_std_17>:HAVE_CXX17>")
