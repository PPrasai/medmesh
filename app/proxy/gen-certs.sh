#!/bin/sh
# M8 T3a (dev only): generates a throwaway CA + server cert (SAN covers both proxy-a/proxy-b
# and localhost) + one client cert (to exercise mTLS enforcement) into a shared volume, once
# per `docker compose up`. Real certs (prod) come from the environment/secrets manager instead
# (ADR-0011/ADR-0012) -- this script never runs in docker-compose.prod.yml.
set -eu

OUT=/certs
if [ -f "$OUT/server.crt" ]; then
  echo "certs already present in $OUT, skipping generation"
  exit 0
fi

mkdir -p "$OUT"
cd "$OUT"

# CA
openssl genrsa -out ca.key 4096 >/dev/null 2>&1
openssl req -x509 -new -nodes -key ca.key -sha256 -days 3650 \
  -subj "/O=MedMesh Dev/CN=MedMesh Dev CA" -out ca.crt >/dev/null 2>&1

# Server cert (shared by proxy-a and proxy-b -- SAN covers both service names + localhost)
openssl genrsa -out server.key 2048 >/dev/null 2>&1
openssl req -new -key server.key -subj "/O=MedMesh Dev/CN=medmesh-admin-proxy" -out server.csr >/dev/null 2>&1
cat > server.ext <<EOF
subjectAltName = DNS:proxy-a,DNS:proxy-b,DNS:localhost,IP:127.0.0.1
EOF
openssl x509 -req -in server.csr -CA ca.crt -CAkey ca.key -CAcreateserial \
  -out server.crt -days 3650 -sha256 -extfile server.ext >/dev/null 2>&1

# Client cert (mTLS test client -- an operator/the future Console would hold their own)
openssl genrsa -out client.key 2048 >/dev/null 2>&1
openssl req -new -key client.key -subj "/O=MedMesh Dev/CN=medmesh-dev-client" -out client.csr >/dev/null 2>&1
openssl x509 -req -in client.csr -CA ca.crt -CAkey ca.key -CAcreateserial \
  -out client.crt -days 3650 -sha256 >/dev/null 2>&1

rm -f server.csr server.ext client.csr
chmod 644 ca.crt server.crt server.key client.crt client.key ca.key
echo "generated dev CA + server + client certs in $OUT"
