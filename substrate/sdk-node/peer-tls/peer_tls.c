#include "peer_tls.h"
#include <openssl/crypto.h>
#include <openssl/evp.h>
#include <openssl/x509.h>

/* Open membership: the TLS transcript proves possession, while the signed
 * discovery record supplies the expected fingerprint for outbound sessions. */
static int verify_node_leaf(X509_STORE_CTX *store, void *unused) {
    (void)unused;
    X509 *leaf = X509_STORE_CTX_get0_cert(store);
    EVP_PKEY *key = leaf ? X509_get0_pubkey(leaf) : NULL;
    return key && EVP_PKEY_is_a(key, "ML-DSA-65") &&
        X509_cmp_current_time(X509_get0_notBefore(leaf)) < 0 &&
        X509_cmp_current_time(X509_get0_notAfter(leaf)) > 0 &&
        X509_verify(leaf, key) == 1;
}

SSL_CTX *silt_peer_context(const char *certificate, const char *private_key) {
    SSL_CTX *ctx = SSL_CTX_new(TLS_method());
    if (!ctx) return NULL;
    if (!SSL_CTX_set_min_proto_version(ctx, TLS1_3_VERSION) ||
        !SSL_CTX_set_max_proto_version(ctx, TLS1_3_VERSION) ||
        !SSL_CTX_set1_groups_list(ctx, "X25519MLKEM768") ||
        !SSL_CTX_set1_sigalgs_list(ctx, "mldsa65") ||
        !SSL_CTX_use_certificate_file(ctx, certificate, SSL_FILETYPE_PEM) ||
        !SSL_CTX_use_PrivateKey_file(ctx, private_key, SSL_FILETYPE_PEM) ||
        !SSL_CTX_check_private_key(ctx) ||
        !EVP_PKEY_is_a(SSL_CTX_get0_privatekey(ctx), "ML-DSA-65")) {
        SSL_CTX_free(ctx);
        return NULL;
    }
    SSL_CTX_set_session_cache_mode(ctx, SSL_SESS_CACHE_OFF);
    SSL_CTX_set_num_tickets(ctx, 0);
    SSL_CTX_set_verify(ctx, SSL_VERIFY_PEER | SSL_VERIFY_FAIL_IF_NO_PEER_CERT, NULL);
    SSL_CTX_set_cert_verify_callback(ctx, verify_node_leaf, NULL);
    return ctx;
}

int silt_peer_matches(SSL *connection, const unsigned char expected_sha384[48]) {
    unsigned char digest[EVP_MAX_MD_SIZE];
    unsigned int length = 0;
    X509 *cert = SSL_get0_peer_certificate(connection);
    return SSL_is_init_finished(connection) && cert &&
        X509_digest(cert, EVP_sha384(), digest, &length) == 1 &&
        length == 48 && CRYPTO_memcmp(digest, expected_sha384, length) == 0;
}
