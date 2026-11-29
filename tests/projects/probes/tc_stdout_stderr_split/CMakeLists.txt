cmake_minimum_required(VERSION 4.1)
project(x C)
try_run(RUNRES COMPILERES SOURCE_FROM_CONTENT split.c "#include <stdio.h>\nint main(void){fputs(\"only-out\\n\",stdout);fputs(\"only-err\\n\",stderr);return 0;}\n" RUN_OUTPUT_STDOUT_VARIABLE outv RUN_OUTPUT_STDERR_VARIABLE errv)
message(STATUS "run=[${RUNRES}] stdout=[${outv}] stderr=[${errv}]")
