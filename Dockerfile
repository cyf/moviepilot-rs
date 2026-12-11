# syntax=docker/dockerfile:1

FROM rust:1.99.1-bookworm AS build
RUN apt-get update \
 && apt-get install -y --no-install-recommends cmake pkg-config \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/app/target \
    cargo build --locked --release -p moviepilot-cli --bins \
 && mkdir -p /out \
 && cp target/release/mpc target/release/mpd /out/ \
 && strip /out/mpc /out/mpd

FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      ca-certificates \
      dbus-bin \
      dbus-daemon \
      gnome-keyring \
      tini \
      tzdata \
 && rm -rf /var/lib/apt/lists/*

ARG MOVIEPILOT_UID=1000
ARG MOVIEPILOT_GID=1000
RUN groupadd --gid "${MOVIEPILOT_GID}" moviepilot \
 && useradd --uid "${MOVIEPILOT_UID}" --gid "${MOVIEPILOT_GID}" \
      --home-dir /data/home --create-home --shell /usr/sbin/nologin moviepilot \
 && mkdir -p /data/profile \
 && chown -R moviepilot:moviepilot /data

COPY --from=build /out/mpc /out/mpd /usr/local/bin/
COPY docker/entrypoint.sh /usr/local/bin/docker-entrypoint.sh
RUN chmod 755 /usr/local/bin/docker-entrypoint.sh

ENV HOME=/data/home \
    USER=moviepilot \
    LOGNAME=moviepilot \
    XDG_DATA_HOME=/data/home/.local/share \
    XDG_CONFIG_HOME=/data/home/.config \
    XDG_CACHE_HOME=/data/home/.cache
VOLUME ["/data"]
EXPOSE 33261 33262
WORKDIR /data/profile
USER moviepilot
HEALTHCHECK --interval=30s --timeout=10s --start-period=60s --retries=3 \
  CMD mpc --profile /data/profile daemon status | grep -q '"state":"running"'
ENTRYPOINT ["/usr/bin/tini", "-g", "--", "/usr/local/bin/docker-entrypoint.sh"]
CMD ["mpd", "--profile", "/data/profile"]
