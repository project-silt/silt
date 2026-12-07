#pragma once
#include "peer_tls.h"
#include <stdint.h>

/* Fixed-width wire format: domain, genesis hash, expiry (big endian), IPv6
 * address (IPv4 mapped if needed), port (big endian), certificate fingerprint.
 * Only use the returned address after successful verification. */
#define SILT_RECORD_BYTES (16 + 32 + 8 + 16 + 2 + 48)
#define SILT_RECORD_SIGNATURE_BYTES 3309
int silt_peer_advertise(SSL_CTX *ctx, const unsigned char genesis[32],
                        uint64_t expires, const unsigned char address[16], uint16_t port,
                        unsigned char record[SILT_RECORD_BYTES],
                        unsigned char signature[SILT_RECORD_SIGNATURE_BYTES]);
int silt_peer_verify_record(X509 *leaf, const unsigned char genesis[32], uint64_t now,
                            const unsigned char record[SILT_RECORD_BYTES],
                            const unsigned char signature[SILT_RECORD_SIGNATURE_BYTES]);
