execute_process(COMMAND /usr/bin/printf [[out \n]] COMMAND /usr/bin/printf [[err \t\n]] OUTPUT_VARIABLE out ERROR_VARIABLE err OUTPUT_STRIP_TRAILING_WHITESPACE ERROR_STRIP_TRAILING_WHITESPACE)
message("out=[${out}] err=[${err}]")
