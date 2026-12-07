# Invoked by sudo with a fixed OpenConnect executable and an argument vector.
# The first two lines are for authentication. EOF on the remaining pipe means
# the desktop app disconnected or exited, even if its process crashed.
export LC_ALL=C
IFS= read -r password && IFS= read -r second || exit 1
{
    printf '%s\n' "$password"
    if [ -n "$second" ]; then printf '%s\n' "$second"; fi
} | "$@" >&2 &
vpn=$!
printf '%s\n' "$vpn"
unset password second
exec 3<&0
(IFS= read -r stop <&3; kill -TERM "$vpn" 2>/dev/null) &
watcher=$!
wait "$vpn"
result=$?
kill "$watcher" 2>/dev/null
wait "$watcher" 2>/dev/null
exit "$result"
