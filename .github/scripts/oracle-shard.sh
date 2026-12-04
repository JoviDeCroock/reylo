#!/bin/sh
# oracle-shard.sh <shard>: prints the directory of each oracle case the shard runs, a line each, for test.yml's
# oracle jobs. A case's database is its name's prefix (`mysql_`, `sqlite_`, `clickhouse_`, `sqlserver_`, Postgres's none), as
# its `dialect` file says. Postgres's cases and MySQL's are split in two by turns (`postgres-1` and `postgres-2`,
# `mysql-1` and `mysql-2`), but mysql_types, which takes as long as half the others together and runs alone
# (`mysql-slow`); the shards on the oldest servers the docs claim (`postgres-14`, `mysql-8.0`) run every case of
# their database.
set -eu
shard=$1
n=0
for dir in oracle/cases/*/; do
  dir=${dir%/}
  name=${dir##*/}
  case "$name" in mysql_*) dialect=mysql ;; sqlite_*) dialect=sqlite ;; clickhouse_*) dialect=clickhouse ;; sqlserver_*) dialect=sqlserver ;; *) dialect=postgres ;; esac
  case "$shard" in
    sqlite | clickhouse | sqlserver) [ "$dialect" != "$shard" ] || echo "$dir" ;;
    postgres-14) [ "$dialect" != postgres ] || echo "$dir" ;;
    mysql-8.0) [ "$dialect" != mysql ] || echo "$dir" ;;
    mysql-slow) [ "$name" != mysql_types ] || echo "$dir" ;;
    postgres-1 | postgres-2 | mysql-1 | mysql-2)
      if [ "$dialect" = "${shard%-*}" ] && [ "$name" != mysql_types ]; then
        n=$((n + 1))
        [ $((n % 2)) -ne $((${shard##*-} % 2)) ] || echo "$dir"
      fi
      ;;
    *)
      echo "oracle-shard.sh: no shard named $shard" >&2
      exit 2
      ;;
  esac
done
