cmake_minimum_required(VERSION 4.1)
project(x C)
try_run(RUNRES COMPILERES SOURCE_FROM_CONTENT run.c "#include <stdio.h>\nint main(void){puts(\"direct-run\");return 0;}\n" RUN_OUTPUT_VARIABLE rout)
message(STATUS "compile=${COMPILERES} run=[${RUNRES}] output=[${rout}]")
