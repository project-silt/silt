FROM goacme/lego@sha256:25e4405a2a400f7d6a2b2802659b72972555805eb9b91a634def160cf69a47ef
RUN apk add --no-cache openssl=3.5.10-r0 socat=1.8.1.3-r1
COPY --chmod=0755 run.sh /usr/local/bin/silt-acme
ENTRYPOINT ["/usr/local/bin/silt-acme"]
