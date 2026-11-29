cmake_minimum_required(VERSION 3.20)
project(Cmp0067NEW C)
cmake_policy(SET CMP0067 NEW)
set(CMAKE_C_STANDARD 90)
set(CMAKE_C_STANDARD_REQUIRED ON)
set(CMAKE_C_EXTENSIONS OFF)
file(WRITE ${CMAKE_CURRENT_BINARY_DIR}/tc.c "int f(void) { for (int i = 0; i < 1; i++) { return i; } return 1; }
int main(void) { return f(); }
")
try_compile(RES ${CMAKE_CURRENT_BINARY_DIR}/tc ${CMAKE_CURRENT_BINARY_DIR}/tc.c)
message(STATUS "RES=${RES}")
