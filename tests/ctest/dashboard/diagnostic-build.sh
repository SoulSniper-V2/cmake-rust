#!/bin/sh
mode=$1
case "$mode" in
  basic)
    cat > warn.c <<'EOF_C'
int warn_function(void)
{
  int unused = 0;
  return 0;
}
EOF_C
    cat > err.c <<'EOF_C'
int error_function(int value)
{
  return value + ;
}
EOF_C
    printf '%s\n' 'ordinary output before the diagnostics'
    gcc -Wall -Wextra -c warn.c -o warn.o 2>&1
    printf '%s\n' 'ordinary output between the diagnostics'
    gcc -c err.c -o err.o 2>&1
    printf '%s\n' 'ordinary output after the diagnostics'
    exit 0
    ;;
  exceptions)
    printf '%s\n' \
      'Makefile:12: *** Error occurred.  Stop.' \
      'Makefile:13: warning: suppressed warning' \
      'plain.c:4:2: warning: kept warning' \
      'plain.c:5: error kept error'
    exit 0
    ;;
  custom)
    printf '%s\n' \
      'custom-pre-zero' \
      'custom-pre-one' \
      'MYFATAL first failure' \
      'custom-post-one' \
      'custom-post-two' \
      'MYFATAL ignored failure' \
      'MYWARN ignored notice' \
      'MYWARN first notice' \
      'tail'
    exit 0
    ;;
  max)
    printf '%s\n' \
      'before diagnostics' \
      'x.c:1: error first' \
      'x.c:2: error second' \
      'x.c:3: warning: first' \
      'x.c:4: warning: second' \
      'after diagnostics'
    exit 0
    ;;
  failquiet)
    printf '%s\n' 'build tool output without diagnostics'
    exit 7
    ;;
  subst)
    printf 'configuration type is %s\n' "$2"
    exit 0
    ;;
  *)
    echo "unknown mode: $mode"
    exit 99
    ;;
esac
