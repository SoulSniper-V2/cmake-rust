file(WRITE src.txt "alpha")
file(WRITE dest.txt "alpha")
file(COPY_FILE src.txt dest.txt ONLY_IF_DIFFERENT RESULT result)
message("result=[${result}]")
