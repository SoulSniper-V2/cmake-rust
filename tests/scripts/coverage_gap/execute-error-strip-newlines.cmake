execute_process(COMMAND /usr/bin/printf [[a\000b\r\nc \t\n]] ERROR_VARIABLE x ERROR_STRIP_TRAILING_WHITESPACE OUTPUT_QUIET)
message("[${x}]")
