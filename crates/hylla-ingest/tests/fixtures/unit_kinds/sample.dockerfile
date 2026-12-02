# Declaration constructs a Dockerfile can carry.
ARG BASE=alpine:3.20
FROM ${BASE} AS build
LABEL org.example.title="sample"
MAINTAINER nobody
ENV APP_HOME=/app
WORKDIR ${APP_HOME}
COPY . .
ADD archive.tar.gz /opt/
RUN echo building && touch /app/out
SHELL ["/bin/sh", "-c"]
USER 1000
EXPOSE 8080
VOLUME ["/data"]
HEALTHCHECK CMD true
STOPSIGNAL SIGTERM
ONBUILD RUN echo child

FROM scratch
COPY --from=build /app/out /out
ENTRYPOINT ["/out"]
CMD ["--help"]
