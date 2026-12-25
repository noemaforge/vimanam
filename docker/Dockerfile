# The published image: vimanam, git, CA certificates and what they need.
# scripts/container/build.sh fills the build context with the released binary,
# its licence, and the release's Cargo.lock, which only the SBOM scanner reads.
#
# Debian rather than a smaller rolling base: the released binary needs glibc
# 2.34, a pinned Debian digest stays pullable, and its packages only change for
# fixes. Dependabot updates the digest.

# Scanned for the SBOM, because the binary itself does not name its crates.
FROM scratch AS release
ARG BUILDKIT_SBOM_SCAN_STAGE=true
COPY vimanam LICENSE Cargo.lock /

FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979

# CI systems mount a checkout that another user owns, at a path that cannot be
# known here, and Git refuses such a repository unless safe.directory lists it.
# bareRepository=explicit keeps part of what "*" gives up: a bare repository
# committed inside a checkout is not picked up, with whatever its config runs.
# In a partial clone, reading a missing object fetches it with the commands the
# repository's config names for that, so it has to be asked for (Git 2.45+).
ENV GIT_NO_LAZY_FETCH=1
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates git \
    && rm -rf /var/lib/apt/lists/* /var/cache/apt/* /var/cache/debconf/*-old \
        /var/log/apt /var/log/dpkg.log \
    && git config --system safe.directory '*' \
    && git config --system safe.bareRepository explicit \
    && groupadd --gid 65532 vimanam \
    && useradd --uid 65532 --gid 65532 --create-home --shell /bin/sh vimanam

COPY --from=release --chmod=0755 /vimanam /usr/local/bin/vimanam
COPY --from=release --chmod=0644 /LICENSE /usr/local/share/licenses/vimanam/LICENSE

ARG VERSION
ARG REVISION
ARG CREATED
LABEL org.opencontainers.image.title="vimanam" \
    org.opencontainers.image.description="Convert OpenAPI, Protobuf and GraphQL contracts to Markdown and find breaking changes" \
    org.opencontainers.image.source="https://github.com/noemaforge/vimanam" \
    org.opencontainers.image.url="https://vimanam.dev/" \
    org.opencontainers.image.documentation="https://docs.vimanam.dev/installation/#container-image" \
    org.opencontainers.image.licenses="Apache-2.0" \
    org.opencontainers.image.version="${VERSION}" \
    org.opencontainers.image.revision="${REVISION}" \
    org.opencontainers.image.created="${CREATED}"

# Numeric, so Kubernetes can check runAsNonRoot.
USER 65532:65532
WORKDIR /work
ENTRYPOINT ["vimanam"]
