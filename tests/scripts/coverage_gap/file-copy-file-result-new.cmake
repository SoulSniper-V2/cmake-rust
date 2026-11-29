file(WRITE src.txt "alpha")
file(COPY_FILE src.txt dest.txt RESULT result)
file(READ dest.txt content)
message("result=[${result}] content=[${content}]")
