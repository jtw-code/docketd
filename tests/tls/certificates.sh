#!/bin/sh
set -eu
# The CA private keys remain on this networkless container's tmpfs.
umask 077
chown 10001:10001 /enrollment
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes \
  -subj /CN=DocketedTestRoot -days 1 -addext basicConstraints=critical,CA:TRUE \
  -keyout root.key -out /roots/root.pem
chmod 444 /roots/root.pem
openssl req -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -subj /CN=DocketedTestIssuer \
  -keyout issuer.key -out issuer.csr
printf 'basicConstraints=critical,CA:TRUE,pathlen:0\nkeyUsage=critical,keyCertSign,cRLSign\n' > issuer.ext
openssl x509 -req -in issuer.csr -CA /roots/root.pem -CAkey root.key -set_serial 10 \
  -days 1 -extfile issuer.ext -out issuer.pem

issue_leaf() {
  dest=$1 name=$2 serial=$3
  openssl req -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -subj "/CN=$name" \
    -keyout "$dest/server.pem" -out leaf.csr
  printf 'basicConstraints=critical,CA:FALSE\nsubjectAltName=DNS:%s\nextendedKeyUsage=serverAuth\n' "$name" > leaf.ext
  openssl x509 -req -in leaf.csr -CA issuer.pem -CAkey issuer.key -set_serial "$serial" \
    -days 1 -extfile leaf.ext -out leaf.pem
  openssl verify -CAfile /roots/root.pem -untrusted issuer.pem -verify_hostname "$name" leaf.pem
  cat leaf.pem issuer.pem > "$dest/chain.pem"
  chown 10001:10001 "$dest/chain.pem" "$dest/server.pem"
}
issue_leaf /direct server 11
issue_leaf /edge proxy 12
openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out /direct/wrong-key.pem
chown 10001:10001 /direct/wrong-key.pem
