# syntax=docker/dockerfile:1.29.0@sha256:572cebbc2b15e6f84c077742952674889cb63cd5e9b80abdffcbe587b6f19183
FROM oven/bun:1.5.0-slim@sha256:87bb0c95059d336a4f0eeb75385e4035a6027e7323ac0d91587c2fa83e44123d AS bun

FROM node:26.15.1-bookworm-slim@sha256:91800df00693b328158b9ed5ed77eb28d63afdba500fed37789eed57dc17e214 AS dependencies
USER node
ENV PATH="/home/node/.local/bin:${PATH}"
WORKDIR /home/node/workspace
RUN npm install --global --prefix /home/node/.local pnpm@12.30.1
# Only manifests here: source and documentation changes keep the installed packages cached.
COPY --chown=node:node --parents package.json pnpm-lock.yaml pnpm-workspace.yaml apps/*/package.json packages/*/package.json server/package.json ./

FROM dependencies AS web-build
# The Web build type-checks with Bun before Vite runs.
COPY --from=bun /usr/local/bin/bun /usr/local/bin/bun
RUN pnpm install --frozen-lockfile --filter @yapper/web...
COPY tsconfig.base.json ./
COPY --chown=node:node packages ./packages
COPY --chown=node:node apps/web ./apps/web
RUN pnpm --filter @yapper/web build && node apps/web/compress.ts

FROM dependencies AS auth-deploy
RUN pnpm install --frozen-lockfile --filter @yapper/auth
COPY apps/auth/src ./apps/auth/src
RUN pnpm --filter @yapper/auth deploy --prod /home/node/auth

FROM bun AS auth
WORKDIR /app
ENV NODE_ENV=production
COPY --from=auth-deploy --chown=0:0 /home/node/auth /app
COPY bunfig.toml /app/bunfig.toml
USER 1000:1000
CMD ["bun", "src/index.ts"]

FROM golang:1.27.5@sha256:3e9fdd830830e9c6005d172aefd8a14aa1fd193c9975c6cb244b7810173f6d1a AS go-build
ENV HOME=/tmp GOPATH=/tmp/go
USER 10001:10001
WORKDIR /workspace/server
COPY server/go.mod server/go.sum ./
RUN go mod download
COPY server/ ./
RUN --mount=type=cache,target=/tmp/.cache/go-build,uid=10001,gid=10001 CGO_ENABLED=0 go build -trimpath -ldflags='-s -w' -o /tmp/yapper ./cmd/yapper

FROM scratch AS server
COPY --from=go-build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=go-build --chown=0:0 /tmp/yapper /yapper
USER 10001:10001
ENTRYPOINT ["/yapper"]

FROM caddy:2.11.9-alpine@sha256:003a97808e781aa9f7e75cc2f43d34d461099031faf5e20faefb9f61126836f0 AS ingress
RUN chown 10003:10003 /data/caddy /config/caddy && chmod 0700 /data/caddy /config/caddy
COPY --from=web-build --chown=0:0 /home/node/workspace/apps/web/dist /srv
COPY deploy/Caddyfile /etc/caddy/Caddyfile
USER 10003:10003
