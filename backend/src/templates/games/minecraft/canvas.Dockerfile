ARG CANVAS_BUILD

RUN curl -s "https://canvasmc.io/api/v2/builds?project=canvas" \
    | jq -r --argjson build "$CANVAS_BUILD" '.builds[] | select(.buildNumber == $build) | .downloadUrl' \
    | xargs wget --output-document /server.jar
