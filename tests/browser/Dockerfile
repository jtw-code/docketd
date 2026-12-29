FROM node:22-bookworm-slim
# This image is solely for network-isolated UI tests. Build with "-" context.
RUN apt-get update && apt-get install -y --no-install-recommends chromium fonts-liberation \
    && apt-get clean
WORKDIR /lab
RUN npm install --ignore-scripts --no-fund --no-audit --no-save playwright-core@1.56.1 axe-core@4.11.0
USER node
