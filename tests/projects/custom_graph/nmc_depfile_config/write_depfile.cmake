file(WRITE "${OUT}" "${MARK}\n")
file(WRITE "${DEPFILE}" "${OUT}: ${DEP}\n")
