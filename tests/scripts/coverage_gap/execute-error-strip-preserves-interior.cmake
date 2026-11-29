execute_process(COMMAND /usr/bin/printf [[  a  \n  b  \n\n]] ERROR_VARIABLE x ERROR_STRIP_TRAILING_WHITESPACE OUTPUT_QUIET)
message("[${x}]")
