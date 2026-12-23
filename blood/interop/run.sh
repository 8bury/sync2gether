#!/usr/bin/env bash
# usage: run.sh "cmdA" "cmdB": cross-connects their stdio
d=$(mktemp -d); trap 'rm -rf "$d"' EXIT; mkfifo $d/a $d/b
timeout 10 $1 < $d/a > $d/b & p=$!
timeout 10 $2 > $d/a < $d/b; b=$?
wait $p; echo "exit: $? / $b"
