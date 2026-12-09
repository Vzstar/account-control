FROM node:22-bookworm-slim AS builder
WORKDIR /src/web

RUN corepack enable && corepack prepare pnpm@11.3.0 --activate

COPY web/package.json web/pnpm-lock.yaml web/pnpm-workspace.yaml web/tsconfig.base.json ./
COPY web/packages/shared-types ./packages/shared-types
COPY web/packages/console ./packages/console

RUN pnpm install --frozen-lockfile --filter @account-control/shared-types... --filter @account-control/console... \
    && pnpm --filter @account-control/shared-types build \
    && pnpm --filter @account-control/console build

FROM nginx:1.27-alpine AS runtime
COPY docker/nginx.conf /etc/nginx/conf.d/default.conf
COPY --from=builder /src/web/packages/console/dist /usr/share/nginx/html

EXPOSE 80
