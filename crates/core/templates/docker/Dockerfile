FROM python:3.12-slim
WORKDIR /app
COPY index.html .
ENV PORT=8000
CMD ["sh", "-c", "python -m http.server ${PORT} --bind 0.0.0.0"]
