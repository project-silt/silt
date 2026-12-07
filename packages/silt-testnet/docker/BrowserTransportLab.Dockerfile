# Chromium and a disposable NSS CA store for the wallet RPC rehearsal.
FROM mcr.microsoft.com/playwright:v1.56.1-noble
RUN apt-get update -qq && apt-get install -y --no-install-recommends libnss3-tools \
    && rm -rf /var/lib/apt/lists/*
