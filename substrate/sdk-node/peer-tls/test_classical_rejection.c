#include "peer_tls.h"
#include <assert.h>
#include <openssl/err.h>

/* Exercise both roles. First give the classical peer an overlapping TLS 1.3
 * key exchange but only classical signatures, then do the converse. */
static void reject(SSL_CTX *client, SSL_CTX *server) {
    SSL *dial = SSL_new(client), *listen = SSL_new(server);
    BIO *a, *b;
    assert(dial && listen && BIO_new_bio_pair(&a, 0, &b, 0));
    SSL_set_bio(dial, a, a);
    SSL_set_bio(listen, b, b);
    SSL_set_connect_state(dial);
    SSL_set_accept_state(listen);
    int fatal = 0;
    for (int i = 0; i < 20 && !fatal; ++i) {
        SSL *roles[] = {dial, listen};
        for (int j = 0; j < 2; ++j) {
            ERR_clear_error();
            int result = SSL_do_handshake(roles[j]);
            if (result == 1) continue;
            int error = SSL_get_error(roles[j], result);
            if (error == SSL_ERROR_SSL) {
                fatal = 1;
                break;
            }
            assert(error == SSL_ERROR_WANT_READ || error == SSL_ERROR_WANT_WRITE);
        }
    }
    assert(fatal && !SSL_is_init_finished(dial) && !SSL_is_init_finished(listen));
    SSL_free(dial);
    SSL_free(listen);
}

int main(int argc, char **argv) {
    assert(argc == 5);
    SSL_CTX *strict = silt_peer_context(argv[1], argv[2]);
    SSL_CTX *other = SSL_CTX_new(TLS_method());
    assert(strict && other);
    assert(SSL_CTX_set_min_proto_version(other, TLS1_3_VERSION));
    assert(SSL_CTX_use_certificate_file(other, argv[3], SSL_FILETYPE_PEM));
    assert(SSL_CTX_use_PrivateKey_file(other, argv[4], SSL_FILETYPE_PEM));
    assert(SSL_CTX_set1_groups_list(other, "X25519MLKEM768"));
    assert(SSL_CTX_set1_sigalgs_list(other, "ed25519"));
    reject(strict, other);
    reject(other, strict);
    assert(SSL_CTX_use_certificate_file(other, argv[1], SSL_FILETYPE_PEM));
    assert(SSL_CTX_use_PrivateKey_file(other, argv[2], SSL_FILETYPE_PEM));
    assert(SSL_CTX_set1_groups_list(other, "X25519"));
    assert(SSL_CTX_set1_sigalgs_list(other, "mldsa65"));
    reject(strict, other);
    reject(other, strict);
    SSL_CTX_free(other);
    SSL_CTX_free(strict);
}
