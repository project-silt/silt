#pragma once
#include <openssl/ssl.h>

/* Both roles use a self-signed ML-DSA-65 leaf. Callers must match the received
 * certificate fingerprint to the authenticated discovery record on dial. */
SSL_CTX *silt_peer_context(const char *certificate, const char *private_key);
int silt_peer_matches(SSL *connection, const unsigned char expected_sha384[48]);
