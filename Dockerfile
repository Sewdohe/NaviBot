FROM rust:1-slim-bookworm AS build
RUN apt-get update && apt-get install -y --no-install-recommends make
WORKDIR /src
COPY . .
RUN cargo build --release --locked

FROM debian:bookworm-slim
COPY --from=build /src/target/release/navi_bot /usr/local/bin/navi_bot
COPY plugins /usr/share/navibot/plugins
RUN useradd --uid 1000 navi && mkdir /data && chown navi /data
USER navi
# navi.db, web.json and plugins/ live here
WORKDIR /data
VOLUME /data
EXPOSE 6284
# The shipped plugins are copied in on first start; after that they're yours to edit
CMD ["sh", "-c", "[ -d plugins ] || cp -r /usr/share/navibot/plugins . ; exec navi_bot --headless"]
