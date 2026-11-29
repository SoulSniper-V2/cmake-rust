file(CONFIGURE OUTPUT out.txt CONTENT "a\nb\n" NEWLINE_STYLE DOS)
file(READ out.txt x HEX)
message("hex=${x}")
