file(WRITE b.txt "x")
file(DIFFERENT result FILES missing.txt b.txt)
message("result=${result}")
