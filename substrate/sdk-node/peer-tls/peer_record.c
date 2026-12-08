#include "peer_record.h"
#include <string.h>

static const unsigned char domain[] = "silt-peer-adv-v1";

int silt_peer_advertise(SSL_CTX *ctx, const unsigned char genesis[32],
                        uint64_t expires, const unsigned char address[16], uint16_t port,
                        unsigned char record[SILT_RECORD_BYTES],
                        unsigned char signature[SILT_RECORD_SIGNATURE_BYTES]) {
    if (!port) return 0;
    memcpy(record, domain, 16);
    memcpy(record + 16, genesis, 32);
    for (int i = 7; i >= 0; --i) {
        record[48 + i] = (unsigned char)expires;
        expires >>= 8;
    }
    memcpy(record + 56, address, 16);
    record[72] = port >> 8;
    record[73] = port & 255;
    unsigned int hash_len = 0;
    if (!X509_digest(SSL_CTX_get0_certificate(ctx), EVP_sha384(), record + 74, &hash_len)
        || hash_len != 48) return 0;
    EVP_MD_CTX *md = EVP_MD_CTX_new();
    size_t len = SILT_RECORD_SIGNATURE_BYTES;
    int ok = md && EVP_DigestSignInit(md, NULL, NULL, NULL, SSL_CTX_get0_privatekey(ctx)) == 1 &&
        EVP_DigestSign(md, signature, &len, record, SILT_RECORD_BYTES) == 1 &&
        len == SILT_RECORD_SIGNATURE_BYTES;
    EVP_MD_CTX_free(md);
    return ok;
}

int silt_peer_verify_record(X509 *leaf, const unsigned char genesis[32], uint64_t now,
                            const unsigned char record[SILT_RECORD_BYTES],
                            const unsigned char signature[SILT_RECORD_SIGNATURE_BYTES]) {
    uint64_t expires = 0;
    for (int i = 0; i < 8; ++i) expires = (expires << 8) | record[48 + i];
    if (memcmp(record, domain, 16) || memcmp(record + 16, genesis, 32) ||
        expires <= now || expires - now > 86400 || !(record[72] | record[73])) return 0;
    unsigned char hash[48];
    unsigned int len;
    EVP_PKEY *key = leaf ? X509_get0_pubkey(leaf) : NULL;
    if (!key || !EVP_PKEY_is_a(key, "ML-DSA-65") ||
        !X509_digest(leaf, EVP_sha384(), hash, &len) || len != 48 ||
        CRYPTO_memcmp(hash, record + 74, 48)) return 0;
    EVP_MD_CTX *md = EVP_MD_CTX_new();
    int ok = md && EVP_DigestVerifyInit(md, NULL, NULL, NULL, key) == 1 &&
        EVP_DigestVerify(md, signature, SILT_RECORD_SIGNATURE_BYTES, record, SILT_RECORD_BYTES) == 1;
    EVP_MD_CTX_free(md);
    return ok;
}
