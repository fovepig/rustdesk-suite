# Builds the self-hosted Pro-compatible control plane (pro/) — API + web console on 21114
FROM rust:1.93 AS build
# Optional apt mirror for CN networks, e.g. --build-arg APT_MIRROR=mirrors.tuna.tsinghua.edu.cn
ARG APT_MIRROR=
RUN if [ -n "$APT_MIRROR" ]; then sed -i "s#http://deb.debian.org#http://$APT_MIRROR#g; s#http://security.debian.org#http://$APT_MIRROR#g" /etc/apt/sources.list.d/debian.sources; fi
# Optional sparse registry mirror, e.g. --build-arg CARGO_MIRROR=rsproxy.cn
ARG CARGO_MIRROR=
RUN apt-get update && apt-get install -y --no-install-recommends libssl-dev pkg-config \
    && rm -rf /var/lib/apt/lists/*
RUN if [ -n "$CARGO_MIRROR" ]; then mkdir -p /usr/local/cargo \
    && printf '[source.crates-io]\nreplace-with = "m"\n[source.m]\nregistry = "sparse+https://%s/index/"\n[net]\ngit-fetch-with-cli = true\n' "$CARGO_MIRROR" \
    > /usr/local/cargo/config.toml; fi
WORKDIR /src
COPY pro/ /src/pro/
RUN cd pro && cargo build --release

FROM debian:trixie-slim AS pro
ARG APT_MIRROR=
RUN if [ -n "$APT_MIRROR" ]; then sed -i "s#http://deb.debian.org#http://$APT_MIRROR#g; s#http://security.debian.org#http://$APT_MIRROR#g" /etc/apt/sources.list.d/debian.sources; fi
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libssl3 \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/pro/target/release/rustdesk-pro /usr/bin/rustdesk-pro
WORKDIR /data
VOLUME /data
EXPOSE 21114
CMD ["rustdesk-pro", "--data", "/data"]
