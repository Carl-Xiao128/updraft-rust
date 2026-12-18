#!/bin/sh
# Creates a self-signed code signing certificate in your login keychain, once per Mac.
# Builds signed with it keep one identity, so macOS keeps the permissions you granted
# across rebuilds. It is not an Apple Developer ID: other Macs still see an unidentified app.
set -eu
NAME="${UPDRAFT_SIGN_IDENTITY:-Updraft Local Signing}"
if security find-certificate -c "$NAME" >/dev/null 2>&1; then
    echo "already there: $NAME"; exit 0
fi
DIR=$(mktemp -d); trap 'rm -rf "$DIR"' EXIT
PASS=$(/usr/bin/openssl rand -hex 16)
cat > "$DIR/cert.conf" <<CONF
[req]
distinguished_name = dn
x509_extensions = ext
prompt = no
[dn]
CN = $NAME
[ext]
basicConstraints = critical,CA:false
keyUsage = critical,digitalSignature
extendedKeyUsage = critical,codeSigning
CONF
/usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -config "$DIR/cert.conf" \
    -keyout "$DIR/key.pem" -out "$DIR/cert.pem" 2>/dev/null
/usr/bin/openssl pkcs12 -export -inkey "$DIR/key.pem" -in "$DIR/cert.pem" -name "$NAME" \
    -out "$DIR/identity.p12" -passout "pass:$PASS"
security import "$DIR/identity.p12" -k "$HOME/Library/Keychains/login.keychain-db" -P "$PASS" -T /usr/bin/codesign
echo "created: $NAME"
