# Stage 1: Build static SPA
FROM node:26-alpine AS builder
WORKDIR /app

COPY package.json package-lock.json* ./
RUN npm ci || npm install

COPY . .
ARG VITE_API_BASE_URL=""
ENV VITE_API_BASE_URL=${VITE_API_BASE_URL}
ARG APP_VERSION=""
RUN APP_VERSION="${APP_VERSION}" npm run build

# Stage 2: Serve with Nginx + /api proxy
FROM nginx:1.31-alpine AS runtime
ARG APP_VERSION=""
LABEL org.opencontainers.image.title="recompilerr-web" \
      org.opencontainers.image.description="Recompilerr web frontend" \
      org.opencontainers.image.version="${APP_VERSION}"
COPY nginx.conf /etc/nginx/conf.d/default.conf
COPY --from=builder /app/dist /usr/share/nginx/html

EXPOSE 80
CMD ["nginx", "-g", "daemon off;"]
