# Builds the self-hosted Pro-compatible control plane (pro/) — API + web console on 21114
FROM rust:1.93 AS build
WORKDIR /src
COPY pro/ /src/pro/
RUN cd pro && cargo build --release

FROM debian:bookworm-slim AS pro
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/pro/target/release/rustdesk-pro /usr/bin/rustdesk-pro
WORKDIR /data
VOLUME /data
EXPOSE 21114
CMD ["rustdesk-pro", "--data", "/data"]
