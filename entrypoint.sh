#!/bin/sh
# Single-container staging: run an ephemeral Redis next to the game server
# when no external REDIS_URL is provided. Data is intentionally in-memory only
# (no save/appendonly): a restart drops sessions and queues, which is fine for
# staging and keeps the container writable-free.
set -eu

if [ -z "${REDIS_URL:-}" ]; then
    redis-server \
        --bind 127.0.0.1 \
        --port 6379 \
        --save "" \
        --appendonly no \
        --dir /tmp &
    export REDIS_URL=redis://127.0.0.1:6379

    # Wait for it to accept connections before the server starts.
    i=0
    until redis-cli -h 127.0.0.1 ping >/dev/null 2>&1; do
        i=$((i + 1))
        if [ "$i" -ge 50 ]; then
            echo "local redis did not start" >&2
            exit 1
        fi
        sleep 0.1
    done
fi

exec "$@"
