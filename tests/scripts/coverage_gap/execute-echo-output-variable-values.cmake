foreach(v IN ITEMS TRUE FALSE 1 0)
  execute_process(COMMAND /usr/bin/printf hello OUTPUT_QUIET ECHO_OUTPUT_VARIABLE ${v} RESULT_VARIABLE r)
  message("${v}:r=${r}")
endforeach()
