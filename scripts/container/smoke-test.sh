#!/usr/bin/env bash
# Check an image loaded into the local Docker daemon the way CI systems use it.
# Pull requests and releases both run this script.
#
# usage: smoke-test.sh IMAGE VERSION amd64|arm64
set -euo pipefail

image=$1 version=$2 arch=$3
work=$(mktemp -d)
trap 'sudo rm -rf "$work"' EXIT

fail() { echo "FAIL: $*" >&2; exit 1; }
pass() { echo "ok: $*"; }
equal() { [ "$2" = "$3" ] || fail "$1: expected '$2', got '$3'"; pass "$1: $3"; }
# exits CODE COMMAND...: run a command, keep its output, require its exit code.
exits() {
  local expected=$1 actual=0
  shift
  "$@" > "$work/log" 2>&1 || actual=$?
  [ "$actual" = "$expected" ] || { cat "$work/log" >&2; fail "exit $actual, not $expected: $*"; }
}

equal "architecture" "$arch" "$(docker image inspect --format '{{.Architecture}}' "$image")"
equal "machine" "$([ "$arch" = arm64 ] && echo aarch64 || echo x86_64)" \
  "$(docker run --rm --entrypoint uname "$image" -m)"
equal "version" "vimanam $version" "$(docker run --rm "$image" --version)"
equal "version label" "$version" \
  "$(docker image inspect --format '{{index .Config.Labels "org.opencontainers.image.version"}}' "$image")"
equal "user" "65532:65532" "$(docker run --rm --entrypoint sh "$image" -c 'echo "$(id -u):$(id -g)"')"
# GitLab clears the entrypoint and writes the job to a shell's standard input.
equal "shell with no entrypoint" "vimanam $version" \
  "$(echo 'command -v grep > /dev/null && vimanam --version' | docker run --rm --interactive --entrypoint '' "$image" sh)"
docker run --rm --entrypoint git "$image" --version
exits 0 docker run --rm --entrypoint git "$image" \
  ls-remote --exit-code https://github.com/noemaforge/vimanam.git HEAD
pass "git over HTTPS with the image's CA certificates"

# A repository whose last commit removes an operation, owned by a user that is
# neither the image's nor this one.
repository=$work/repository
spec() {
  printf 'openapi: 3.0.3\ninfo: {title: Pets, version: "%s"}\npaths:\n' "$1"
  printf '  /pets:\n    get: {responses: {"200": {description: OK}}}\n'
}
git init --quiet "$repository"
mkdir "$repository/api"
commit() {
  git -C "$repository" add --all
  git -C "$repository" -c user.name=test -c user.email=test@example.invalid \
    -c commit.gpgsign=false commit --quiet --message "$1"
}
{ spec 1; printf '    delete: {responses: {"204": {description: Gone}}}\n'; } > "$repository/api/openapi.yaml"
commit "Two operations"
spec 2 > "$repository/api/openapi.yaml"
commit "Remove DELETE /pets"
mkdir -m 0777 "$work/reports"
git clone --quiet --bare "$repository" "$work/bare.git"
mv "$work/bare.git" "$repository/bare.git"
# The same repository as a partial clone that lacks the older spec. Its config
# names a command for fetching it, which here leaves a file behind.
partial=$work/partial
cp -R "$repository" "$partial"
missing=$(git -C "$partial" rev-parse HEAD~1:api/openapi.yaml)
rm -f "$partial/.git/objects/${missing:0:2}/${missing:2}"
git -C "$partial" config remote.origin.promisor true
git -C "$partial" config remote.origin.partialclonefilter blob:none
git -C "$partial" config remote.origin.url /nowhere
git -C "$partial" config remote.origin.uploadpack 'touch /reports/fetched;'
sudo chown -R 23456:23456 "$repository" "$partial"

mounts=(--volume "$repository:/repository:ro" --volume "$work/reports:/reports" --workdir /repository)
diff=(diff --spec api/openapi.yaml --to-ref HEAD --fail-on-breaking)
locked=(docker run --rm --read-only --network none --cap-drop ALL --security-opt no-new-privileges)

exits 0 "${locked[@]}" "${mounts[@]}" "$image" "${diff[@]}" --from-ref HEAD
pass "no change between equal refs, repository owned by another user"

# The image's user, then one it has no account for, as Jenkins runs it.
for user in 65532:65532 34567:34567; do
  report=$work/reports/${user%:*}.json
  exits 3 "${locked[@]}" --user "$user" "${mounts[@]}" "$image" "${diff[@]}" \
    --from-ref HEAD~1 --format json --output "/reports/${user%:*}.json"
  equal "breaking changes as $user" 1 "$(jq .summary.breaking "$report")"
done

# The documented opt-out. It also proves that the repository above really
# needed the image's safe.directory setting.
exits 1 "${locked[@]}" "${mounts[@]}" --env GIT_CONFIG_COUNT=1 \
  --env GIT_CONFIG_KEY_0=safe.directory --env GIT_CONFIG_VALUE_0= \
  "$image" "${diff[@]}" --from-ref HEAD~1
pass "Git's ownership check can be restored"
exits 3 "${locked[@]}" "${mounts[@]}" --env GIT_CONFIG_COUNT=2 \
  --env GIT_CONFIG_KEY_0=safe.directory --env GIT_CONFIG_VALUE_0= \
  --env GIT_CONFIG_KEY_1=safe.directory --env GIT_CONFIG_VALUE_1=/repository \
  "$image" "${diff[@]}" --from-ref HEAD~1
pass "and limited to one directory"

# Each setting that makes up for the missing ownership check, and then the same
# without it, which proves that the setting is what made the difference.
bare=("${mounts[@]}" --entrypoint git)
exits 128 "${locked[@]}" "${bare[@]}" "$image" -C bare.git rev-parse HEAD
grep -q "safe.bareRepository is 'explicit'" "$work/log" || { cat "$work/log" >&2; fail "another error"; }
exits 0 "${locked[@]}" "${bare[@]}" --env GIT_CONFIG_COUNT=1 \
  --env GIT_CONFIG_KEY_0=safe.bareRepository --env GIT_CONFIG_VALUE_0=all \
  "$image" -C bare.git rev-parse HEAD
pass "Git ignores a bare repository inside the checkout"

mounts=(--volume "$partial:/repository:ro" --volume "$work/reports:/reports" --workdir /repository)
exits 1 "${locked[@]}" "${mounts[@]}" "$image" "${diff[@]}" --from-ref HEAD~1
[ ! -e "$work/reports/fetched" ] || fail "a partial clone's config ran a command"
exits 1 "${locked[@]}" "${mounts[@]}" --env GIT_NO_LAZY_FETCH=0 "$image" "${diff[@]}" --from-ref HEAD~1
[ -e "$work/reports/fetched" ] || { cat "$work/log" >&2; fail "the partial clone needs no fetch"; }
pass "Git does not fetch for a partial clone unless asked to"

echo "All checks passed for $image ($arch)"
