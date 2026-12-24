# Stage 1: Build static SPA
FROM node:22-alpine AS builder
WORKDIR /app

COPY package.json package-lock.json* ./
RUN npm ci || npm install

COPY . .
ARG VITE_API_BASE_URL=""
ENV VITE_API_BASE_URL=${VITE_API_BASE_URL}
RUN npm run build

# Stage 2: Serve with Nginx + /api proxy
FROM nginx:1.27-alpine AS runtime
ARG APP_VERSION=1.0.0
LABEL org.opencontainers.image.title="recompilerr-web" \
      org.opencontainers.image.description="Recompilerr web frontend" \
      org.opencontainers.image.version="${APP_VERSION}"
COPY nginx.conf /etc/nginx/conf.d/default.conf
COPY --from=builder /app/dist /usr/share/nginx/html

EXPOSE 80
CMD ["nginx", "-g", "daemon off;"]
