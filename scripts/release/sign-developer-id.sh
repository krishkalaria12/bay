# Sourced by the release scripts, which define $identity and die.

# Signs with Developer ID and a timestamp; the arguments are codesign's other options and the path, last.
sign() {
  local attempt
  for attempt in 1 2 3 4 5; do
    codesign --force --timestamp --sign "$identity" "$@" && return 0
    echo "    signing failed (attempt $attempt), likely no timestamp from Apple; retrying" >&2
    sleep 5
  done
  die "couldn't sign ${*: -1}"
}
