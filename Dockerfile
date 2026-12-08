# syntax=docker/dockerfile:1.29.0@sha256:572cebbc2b15e6f84c077742952674889cb63cd5e9b80abdffcbe587b6f19183
FROM node:26.14.0-bookworm-slim@sha256:c54438ba7af5c051f986abcbd084d07111a0c442343f3c27941806a4dddcb57c AS dependencies
WORKDIR /workspace
RUN npm install --global pnpm@12.26.0
COPY . .
RUN pnpm install --frozen-lockfile

FROM dependencies AS web-build
RUN pnpm --filter @yapper/web build

FROM dependencies AS auth-deploy
RUN pnpm --filter @yapper/auth deploy --prod /out/auth

FROM oven/bun:1.4.5-slim@sha256:b780593f3e10918cbdaec3d5a08d52224b9198069a65eb47812085c2ec007643 AS auth
WORKDIR /app
ENV NODE_ENV=production
COPY --from=auth-deploy --chown=bun:bun /out/auth /app
COPY --chown=bun:bun bunfig.toml /app/bunfig.toml
USER bun
CMD ["bun", "src/index.ts"]

FROM golang:1.27.4@sha256:6c84d962396dfb090cedb41e7ec9e9f979888641bb159a317a2bcb11c4f99bd5 AS go-build
WORKDIR /workspace/server
COPY server/go.mod server/go.sum ./
RUN go mod download
COPY server/ ./
RUN CGO_ENABLED=0 go build -trimpath -ldflags='-s -w' -o /out/yapper ./cmd/yapper

FROM scratch AS server
COPY --from=go-build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=go-build /out/yapper /yapper
USER 10001:10001
ENTRYPOINT ["/yapper"]

FROM caddy:2.11.9-alpine@sha256:003a97808e781aa9f7e75cc2f43d34d461099031faf5e20faefb9f61126836f0 AS ingress
COPY --from=web-build /workspace/apps/web/dist /srv
COPY deploy/Caddyfile /etc/caddy/Caddyfile
