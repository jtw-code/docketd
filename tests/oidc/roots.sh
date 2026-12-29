#!/bin/sh
# This CA exists only on the certificate generator's private tmpfs.
set -eu
umask 077
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes \
  -subj /CN=DisposableTestRoot -days 1 -addext basicConstraints=critical,CA:TRUE \
  -keyout ca.key -out /roots/root.pem
chmod 444 /roots/root.pem
issue() {
  openssl req -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -subj "/CN=$1" \
    -keyout "$2/server.pem" -out server.csr
  printf 'basicConstraints=critical,CA:FALSE\nsubjectAltName=DNS:%s\nextendedKeyUsage=serverAuth\n' "$1" > extensions
  openssl x509 -req -in server.csr -CA /roots/root.pem -CAkey ca.key -set_serial "$3" \
    -days 1 -extfile extensions -out "$2/chain.pem"
  openssl verify -CAfile /roots/root.pem -verify_hostname "$1" "$2/chain.pem"
}
issue server /conf 10
issue identity /identity 11
if test -d /ingress; then issue proxy /ingress 12; fi
chown 1000:0 /identity/*.pem
