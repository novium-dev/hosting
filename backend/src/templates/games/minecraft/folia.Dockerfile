ARG MINECRAFT_VERSION
ARG FOLIA_BUILD

RUN curl -s "https://fill.papermc.io/v3/projects/folia/versions/$MINECRAFT_VERSION/builds/$FOLIA_BUILD" \
    | jq -r '.downloads["server:default"].url' \
    | xargs wget --output-document /server.jar
