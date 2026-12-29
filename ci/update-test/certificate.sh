#!/usr/bin/env bash
# certificate.sh DIR: a certificate for github.com from an authority made here, valid for two days: DIR/chain.crt and key.pem, and
# the authority's certificate DIR/ca.crt. The authority's key is gone when this ends, so it can sign nothing else.
set -euo pipefail
umask 077
dir=$1
trap 'rm -f "$dir/ca.key" "$dir/csr" "$dir/config"' EXIT
cat > "$dir/config" <<'CNF'
[req]
distinguished_name=dn
prompt=no
[dn]
CN=DashPay Desktop update test on this machine
[ca]
basicConstraints=critical,CA:TRUE
keyUsage=critical,keyCertSign,cRLSign
subjectKeyIdentifier=hash
[leaf]
basicConstraints=critical,CA:FALSE
keyUsage=critical,digitalSignature
extendedKeyUsage=serverAuth
subjectAltName=DNS:github.com
CNF
openssl ecparam -name prime256v1 -genkey -noout -out "$dir/ca.key"
openssl ecparam -name prime256v1 -genkey -noout -out "$dir/key.pem"
openssl req -x509 -new -key "$dir/ca.key" -sha256 -days 2 -config "$dir/config" -extensions ca -out "$dir/ca.crt"
# Git Bash would take the subject for a path.
MSYS2_ARG_CONV_EXCL='/CN=' openssl req -new -key "$dir/key.pem" -config "$dir/config" -subj /CN=github.com -out "$dir/csr"
openssl x509 -req -in "$dir/csr" -CA "$dir/ca.crt" -CAkey "$dir/ca.key" -set_serial 2 -sha256 -days 2 \
  -extfile "$dir/config" -extensions leaf -out "$dir/leaf.crt" 2> /dev/null
cat "$dir/leaf.crt" "$dir/ca.crt" > "$dir/chain.crt"
