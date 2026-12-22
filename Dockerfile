# syntax=docker/dockerfile:1.29.0@sha256:572cebbc2b15e6f84c077742952674889cb63cd5e9b80abdffcbe587b6f19183
FROM node:26.15.0-bookworm-slim@sha256:4a5807762790d6e489c993634938788d597859e636be4c5219f4f3690119ba2f AS dependencies
WORKDIR /workspace
RUN npm install --global pnpm@12.29.0
# Only manifests here: source and documentation changes keep the installed packages cached.
COPY --parents package.json pnpm-lock.yaml pnpm-workspace.yaml apps/*/package.json packages/*/package.json server/package.json ./

FROM dependencies AS web-build
RUN pnpm install --frozen-lockfile --filter @yapper/web...
COPY tsconfig.base.json ./
COPY packages ./packages
COPY apps/web ./apps/web
RUN pnpm --filter @yapper/web build

FROM dependencies AS auth-deploy
RUN pnpm install --frozen-lockfile --filter @yapper/auth
COPY apps/auth ./apps/auth
RUN pnpm --filter @yapper/auth deploy --prod /out/auth

FROM oven/bun:1.4.5-slim@sha256:b780593f3e10918cbdaec3d5a08d52224b9198069a65eb47812085c2ec007643 AS auth
WORKDIR /app
ENV NODE_ENV=production
COPY --from=auth-deploy --chown=bun:bun /out/auth /app
COPY --chown=bun:bun bunfig.toml /app/bunfig.toml
USER bun
CMD ["bun", "src/index.ts"]

FROM golang:1.27.5@sha256:69a66737734b5ce5a8fd0d5f4a6f2cfa052d4c5771d9617947b0603680551deb AS go-build
WORKDIR /workspace/server
COPY server/go.mod server/go.sum ./
RUN go mod download
COPY server/ ./
RUN --mount=type=cache,target=/root/.cache/go-build CGO_ENABLED=0 go build -trimpath -ldflags='-s -w' -o /out/yapper ./cmd/yapper

FROM scratch AS server
COPY --from=go-build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=go-build /out/yapper /yapper
USER 10001:10001
ENTRYPOINT ["/yapper"]

FROM caddy:2.11.9-alpine@sha256:003a97808e781aa9f7e75cc2f43d34d461099031faf5e20faefb9f61126836f0 AS ingress
COPY --from=web-build /workspace/apps/web/dist /srv
COPY deploy/Caddyfile /etc/caddy/Caddyfile
