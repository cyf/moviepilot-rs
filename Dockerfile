# syntax=docker/dockerfile:1

FROM rust:1-trixie AS build
RUN apt-get update \
 && apt-get install -y --no-install-recommends cmake musl-tools pkg-config \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/app/target \
    target="$(rustc "+${RUST_VERSION}" -vV | sed -n 's/^host: \(.*\)-gnu\(.*\)$/\1-musl\2/p')" \
 && rustup target add --toolchain "${RUST_VERSION}" "$target" \
 && TARGET_CC=musl-gcc RUSTFLAGS="-C linker=musl-gcc" \
      cargo "+${RUST_VERSION}" build --locked --release --target "$target" -p moviepilot-cli --bins \
 && mkdir -p /out \
 && cp "target/$target/release/mpc" "target/$target/release/mpd" /out/ \
 && strip /out/mpc /out/mpd

FROM alpine:3
RUN apk add --no-cache ca-certificates python3 tini tzdata

ARG MOVIEPILOT_UID=1000
ARG MOVIEPILOT_GID=1000
RUN mkdir -p /data \
 && addgroup -g "${MOVIEPILOT_GID}" moviepilot \
 && adduser -D -u "${MOVIEPILOT_UID}" -G moviepilot -h /data/home -s /sbin/nologin moviepilot \
 && chown -R moviepilot:moviepilot /data

COPY --from=build /out/mpc /out/mpd /usr/local/bin/
COPY packages/compat/bridge/ /usr/local/bin/compat/bridge/
COPY docker/entrypoint.sh /usr/local/bin/docker-entrypoint.sh
RUN chmod 755 /usr/local/bin/docker-entrypoint.sh

ENV DOCKER_CONTAINER=true \
    MOVIEPILOT_PYTHON_PATH=/usr/bin/python3 \
    USER=moviepilot
VOLUME ["/data"]
EXPOSE 3032 33262
WORKDIR /data
USER moviepilot
RUN /sbin/tini --version && mpc --version && mpd --version \
 && "$MOVIEPILOT_PYTHON_PATH" -I -B -c 'import runpy; runpy.run_path("/usr/local/bin/compat/bridge/host.py")'
HEALTHCHECK --interval=30s --timeout=10s --start-period=60s --retries=3 \
  CMD mpc daemon status | grep -q '"state":"running"'
ENTRYPOINT ["/sbin/tini", "-g", "--", "/usr/local/bin/docker-entrypoint.sh"]
CMD ["mpd"]
